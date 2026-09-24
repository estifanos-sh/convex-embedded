//! The semantic-invalid corpus driven through every device ingest path: pull admission, checkpoint
//! import, and hydration. Each attempt must reach its case's documented verdict, and the field must
//! stay readable afterwards whatever the verdict was.

use std::path::PathBuf;

use serde_json::Value;

use super::MergeField;
use crate::types::MergeFieldKind;

fn semantic(file: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../protocol/merge/invalid/semantic")
        .join(file);
    serde_json::from_slice(&std::fs::read(path).expect("corpus")).expect("corpus json")
}

fn frames(section: &Value) -> Vec<Vec<u8>> {
    section
        .as_array()
        .into_iter()
        .flatten()
        .map(|frame| merge::bytes::decode_hex(frame.as_str().expect("hex")).expect("hex"))
        .collect()
}

fn checkpoint(frames: &[Vec<u8>]) -> Vec<u8> {
    merge::checkpoint::Checkpoint::new(frames.iter().map(Vec::as_slice).collect()).encode()
}

#[derive(Clone, Copy, Debug)]
enum Path {
    Pull,
    Checkpoint,
    Hydrate,
}

impl Path {
    const ALL: [Self; 3] = [Self::Pull, Self::Checkpoint, Self::Hydrate];

    const fn name(self) -> &'static str {
        match self {
            Self::Pull => "pull",
            Self::Checkpoint => "checkpoint",
            Self::Hydrate => "hydrate",
        }
    }

    /// Admit the accepted history, one earlier update per group, or the checkpoint that folds it.
    fn history(
        self,
        field: &mut MergeField,
        kind: MergeFieldKind,
        frames: &[Vec<u8>],
    ) -> Result<(), String> {
        match self {
            Self::Checkpoint => field.admit_checkpoint(kind, &checkpoint(frames)),
            Self::Pull | Self::Hydrate => frames
                .iter()
                .try_for_each(|frame| self.update(field, kind, frame)),
        }
        .map_err(|error| error.to_string())
    }

    /// Admit an attempt as the one update it travels as: a frame, or a container of its frames.
    fn attempt(
        self,
        field: &mut MergeField,
        kind: MergeFieldKind,
        frames: &[Vec<u8>],
    ) -> Result<(), crate::StorageError> {
        match (self, frames) {
            (Self::Checkpoint, frames) => field.admit_checkpoint(kind, &checkpoint(frames)),
            (_, [frame]) => self.update(field, kind, frame),
            (_, frames) => self.update(field, kind, &checkpoint(frames)),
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

/// The field as a device read projects it; a field that holds groups it cannot project is the
/// poison the corpus must never leave behind.
fn read(field: &MergeField, kind: MergeFieldKind) -> Result<Value, String> {
    super::merge_doc_value(field, kind).map_err(|error| error.to_string())
}

/// Why `path` misses the case's verdict, or `None` when it meets it.
/// The reasons an admitted operation holds no place; `field.inert.list` must name each one.
const LISTED_REASONS: [&str; 3] = [
    "structuralIdentityNotLive",
    "treeCycle",
    "invalidTextMarkRange",
];

fn judge(case: &Value, production: &Value, path: Path) -> Option<String> {
    let kind: MergeFieldKind =
        serde_json::from_value(production["field"].clone()).expect("field kind");
    let accepted = frames(&production["accepted"]);
    let attempt = frames(&production["attempt"]);
    let mut field = MergeField::default();
    if let Err(error) = path.history(&mut field, kind, &accepted) {
        return Some(format!("accepted prefix refused: {error}"));
    }
    let before = match read(&field, kind) {
        Ok(value) => value,
        Err(error) => return Some(format!("accepted prefix unreadable: {error}")),
    };
    let mut working = field.fork();
    let admitted = path.attempt(&mut working, kind, &attempt);
    if admitted.is_ok() {
        field = working;
    }
    let after = match read(&field, kind) {
        Ok(value) => value,
        Err(error) => return Some(format!("field unreadable after the attempt: {error}")),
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
            return Some(format!("reopening what the field holds failed: {error}"));
        }
    }
    match read(&reopened, kind) {
        Ok(value) if value == after => {}
        Ok(value) => return Some(format!("reopened field reads {value}, not {after}")),
        Err(error) => return Some(format!("reopened field unreadable: {error}")),
    }
    let verdict = &case["expected"]["verdict"];
    let unchanged = after == before;
    let missed = |reason: &str| Some(format!("{reason}; admission said {admitted:?}"));
    if let Some(code) = verdict["refused"].as_str() {
        return match (&admitted, unchanged) {
            (Err(crate::StorageError::Inadmissible(refusal)), true) if refusal.code() == code => {
                None
            }
            (Err(_), false) => missed("refused but the field changed"),
            (Err(_), true) | (Ok(()), _) => missed(&format!("expected refusal {code}")),
        };
    }
    if let Some(reason) = verdict["reason"].as_str() {
        let listed = field.inert(kind).is_ok_and(|inert| {
            inert
                .iter()
                .any(|(_, listed)| serde_json::to_value(listed).ok() == Some(Value::from(reason)))
        });
        if admitted.is_ok() && LISTED_REASONS.contains(&reason) && !listed {
            return missed(&format!("the field lists no {reason} operation"));
        }
    }
    if verdict["deferred"].as_bool() == Some(true) || verdict["admitted"] == "inert" {
        return match (&admitted, unchanged) {
            (Ok(()), true) => None,
            (Ok(()), false) => missed("held without effect expected, but the field changed"),
            (Err(_), _) => missed("expected admission without effect"),
        };
    }
    if verdict["admitted"] == "merged" {
        return admitted
            .err()
            .map(|error| format!("expected admission; admission said {error}"));
    }
    let idempotent = verdict["idempotent"].as_bool() == Some(true);
    match (&admitted, unchanged, idempotent) {
        (Ok(()), true, true) | (Ok(()), false, false) => None,
        (Ok(()), false, true) => missed("a replay changed the field"),
        (Ok(()), true, false) => missed("admitted but had no effect"),
        (Err(_), _, _) => missed("expected admission"),
    }
}

/// Every case × path that misses its verdict, as `file/case@path: reason`.
fn misses() -> Vec<String> {
    let production = semantic("production.json");
    let mut misses = Vec::new();
    for file in [
        "admission.json",
        "cross-reference-and-authoring.json",
        "group-structure.json",
    ] {
        for case in semantic(file)["cases"].as_array().expect("cases") {
            let name = case["name"].as_str().expect("name");
            let key = format!("{file}/{name}");
            for path in Path::ALL {
                if let Some(reason) = judge(case, &production[&key], path) {
                    misses.push(format!("{key}@{}: {reason}", path.name()));
                }
            }
        }
    }
    misses
}

#[test]
fn every_device_path_meets_every_semantic_verdict() {
    let misses = misses();
    assert!(misses.is_empty(), "{}", misses.join("\n"));
}
