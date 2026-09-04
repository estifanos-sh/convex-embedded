//! Tiny stateful Loro checkpoint compactor for Convex's default WebAssembly runtime.
//!
//! The ABI deliberately owns no transport, storage, hashing, or projection logic. The trusted
//! component mutation pages immutable checkpoint bytes and effects into one instance to verify the
//! effect it carries, then exports the folded history-preserving checkpoint back through it.

use std::{
    alloc::{alloc, dealloc, handle_alloc_error, Layout},
    cell::RefCell,
    ptr,
};

#[cfg(feature = "scalar")]
use convex_loro::hosted_state::{
    ExportMode, Handler, HandlerTrait, LoroDoc, LoroValue, ValueOrHandler,
};
#[cfg(all(feature = "loro", not(feature = "scalar")))]
use convex_loro::hosted_state::{LoroDoc, LoroValue};
#[cfg(all(feature = "loro", not(feature = "scalar")))]
use convex_loro::layout::JSON_LEAF;
#[cfg(any(feature = "scalar", feature = "verify"))]
use convex_loro::layout::SEED_PEER;
#[cfg(feature = "scalar")]
use convex_loro::layout::{FIELD_VALUE, JSON_LEAF, ROOT, SET_MARKER};
#[cfg(all(feature = "verify", not(any(feature = "scalar", feature = "loro"))))]
use convex_loro::Compactor;
#[cfg(any(feature = "scalar", feature = "verify"))]
use serde::Deserialize;
#[cfg(any(feature = "scalar", feature = "loro", feature = "verify"))]
use serde_json::Value as JsonValue;
#[cfg(any(feature = "scalar", feature = "verify"))]
use sha2::{Digest, Sha256};

#[cfg(all(
    target_arch = "wasm32",
    target_os = "unknown",
    any(feature = "scalar", feature = "loro")
))]
mod random {
    #[link(wasm_import_module = "env")]
    extern "C" {
        fn random_get(pointer: *mut u8, len: usize) -> i32;
    }

    pub(super) fn fill(bytes: &mut [u8]) -> Result<(), getrandom::Error> {
        // SAFETY: the host may write exactly the slice passed to this import.
        match unsafe { random_get(bytes.as_mut_ptr(), bytes.len()) } {
            0 => Ok(()),
            _ => Err(getrandom::Error::UNSUPPORTED),
        }
    }
}

#[cfg(all(
    target_arch = "wasm32",
    target_os = "unknown",
    any(feature = "scalar", feature = "loro")
))]
getrandom::register_custom_getrandom!(random::fill);

thread_local! {
    static OUTPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static ERROR: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    #[cfg(any(feature = "scalar", feature = "loro"))]
    static VERIFY_BASE: RefCell<LoroDoc> = RefCell::new(LoroDoc::new());
    #[cfg(all(feature = "verify", not(any(feature = "scalar", feature = "loro"))))]
    static VERIFY_BASE: RefCell<Compactor> = RefCell::new(Compactor::new());
}

#[cfg(any(feature = "scalar", feature = "verify"))]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct VerifyRequest {
    kind: VerifyKind,
    peer_id: String,
    /// Every CRDT peer the calling client has registered. A structural effect is authored by an
    /// application-owned document with its own peer, so one client legitimately presents several;
    /// the set is bounded by the caller and never widens to "any peer".
    #[cfg(feature = "verify")]
    #[serde(default)]
    peers: Vec<String>,
    #[cfg(feature = "scalar")]
    #[serde(default)]
    seed: Option<String>,
    intent: JsonValue,
}

#[cfg(any(feature = "scalar", feature = "verify"))]
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum VerifyKind {
    Text,
    Count,
    Set,
    Loro,
}

fn error_write(error: impl std::fmt::Display) -> i32 {
    ERROR.with_borrow_mut(|bytes| {
        bytes.clear();
        bytes.extend_from_slice(error.to_string().as_bytes());
    });
    -1
}

/// Reserve an input buffer in linear memory. The caller must release it with [`input_free`].
#[unsafe(no_mangle)]
pub extern "C" fn input_alloc(len: usize) -> *mut u8 {
    if len == 0 {
        return ptr::null_mut();
    }

    let layout = Layout::array::<u8>(len).expect("input allocation exceeds the address space");
    // SAFETY: `layout` is non-zero and was constructed for exactly `len` bytes.
    let pointer = unsafe { alloc(layout) };
    if pointer.is_null() {
        handle_alloc_error(layout);
    }
    pointer
}

/// Release an input buffer previously returned by [`input_alloc`].
///
/// # Safety
///
/// `pointer` and `len` must name an allocation returned by [`input_alloc`] in this instance.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn input_free(pointer: *mut u8, len: usize) {
    if len > 0 && !pointer.is_null() {
        let layout = Layout::array::<u8>(len).expect("input allocation exceeds the address space");
        // SAFETY: the caller promises that this exact pointer/layout pair came from `input_alloc`.
        unsafe { dealloc(pointer, layout) };
    }
}

/// Clear the causal base used by [`intent_verify`]. The caller imports the field checkpoint and
/// any immutable tail effects with [`verify_base_import`] before verifying the next effect.
#[unsafe(no_mangle)]
#[cfg(any(feature = "scalar", feature = "verify", feature = "loro"))]
pub extern "C" fn verify_reset() {
    #[cfg(any(feature = "scalar", feature = "loro"))]
    VERIFY_BASE.with_borrow_mut(|doc| *doc = LoroDoc::new());
    #[cfg(all(feature = "verify", not(any(feature = "scalar", feature = "loro"))))]
    VERIFY_BASE.with_borrow_mut(|compactor| *compactor = Compactor::new());
}

/// Add one checkpoint or immutable causal effect to the verifier's authoritative base.
///
/// # Safety
///
/// `pointer..pointer + len` must be readable linear memory owned by this instance.
#[unsafe(no_mangle)]
#[cfg(any(feature = "scalar", feature = "verify", feature = "loro"))]
pub unsafe extern "C" fn verify_base_import(pointer: *const u8, len: usize) -> i32 {
    if len == 0 || pointer.is_null() {
        return error_write("Loro verification base is empty");
    }
    // SAFETY: upheld by the exported ABI contract above.
    let bytes = unsafe { std::slice::from_raw_parts(pointer, len) };
    #[cfg(any(feature = "scalar", feature = "loro"))]
    let valid = VERIFY_BASE.with_borrow_mut(|doc| doc.import(bytes));
    #[cfg(all(feature = "verify", not(any(feature = "scalar", feature = "loro"))))]
    let valid = VERIFY_BASE.with_borrow_mut(|compactor| compactor.decode(bytes));
    match valid {
        Ok(()) => 0,
        Err(error) => error_write(error),
    }
}

/// Verify that `candidate` is exactly the canonical Loro update for a trusted intent and peer.
///
/// `intent` is UTF-8 JSON: `{ kind, peerId, seed?, intent }`. The peer id must be bound by the
/// caller to the authenticated client runtime. `seed`, when present, is a deterministic initial
/// JSON value authored with the reserved seed peer before the intent peer writes. The return is
/// `1` for valid and `0` for invalid; diagnostics remain in `error_*` and never become state.
///
/// # Safety
///
/// Both pointer/length pairs must name readable linear memory owned by this instance.
#[unsafe(no_mangle)]
#[cfg(any(feature = "scalar", feature = "verify"))]
pub unsafe extern "C" fn intent_verify(
    intent_pointer: *const u8,
    intent_len: usize,
    candidate_pointer: *const u8,
    candidate_len: usize,
) -> i32 {
    if intent_len == 0
        || candidate_len == 0
        || intent_pointer.is_null()
        || candidate_pointer.is_null()
    {
        return 0;
    }
    // SAFETY: upheld by the exported ABI contract above.
    let intent = unsafe { std::slice::from_raw_parts(intent_pointer, intent_len) };
    // SAFETY: upheld by the exported ABI contract above.
    let candidate = unsafe { std::slice::from_raw_parts(candidate_pointer, candidate_len) };
    match verify_intent(intent, candidate) {
        Ok(true) => 1,
        Ok(false) => 0,
        Err(error) => {
            error_write(error);
            0
        }
    }
}

#[cfg(any(feature = "scalar", feature = "verify"))]
fn verify_intent(intent: &[u8], candidate: &[u8]) -> Result<bool, String> {
    let request =
        serde_json::from_slice::<VerifyRequest>(intent).map_err(|error| error.to_string())?;
    if request.intent.get("op").and_then(JsonValue::as_str) == Some("initialize") {
        #[cfg(not(feature = "scalar"))]
        return Ok(false);
        #[cfg(feature = "scalar")]
        {
            if request.peer_id != SEED_PEER.to_string() {
                return Ok(false);
            }
            if !VERIFY_BASE.with_borrow(|base| base.oplog_vv().is_empty()) {
                return Ok(false);
            }
            let value = request
                .intent
                .get("value")
                .ok_or_else(|| "initialize intent must carry value".to_owned())?;
            let doc = LoroDoc::new();
            let version = doc.oplog_vv();
            doc.set_peer_id(SEED_PEER)
                .map_err(|error| error.to_string())?;
            apply_seed(
                &doc,
                &request.kind,
                &serde_json::to_string(value).map_err(|error| error.to_string())?,
            )?;
            doc.commit();
            return doc
                .export(ExportMode::updates(&version))
                .map(|expected| expected == candidate)
                .map_err(|error| error.to_string());
        }
    }
    if matches!(request.kind, VerifyKind::Loro) {
        #[cfg(not(feature = "verify"))]
        return Ok(false);
        #[cfg(feature = "verify")]
        {
            let expected = request
                .intent
                .get("updateHash")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| "loro intent must carry updateHash".to_owned())?;
            let peer_id = exact_peer_id(&request.peer_id)?;
            if peer_id == SEED_PEER || hex(&Sha256::digest(candidate)) != expected {
                return Ok(false);
            }
            // The declaring peer is registered by the caller before it verifies, so it is always a
            // member; `peers` adds the client's other live document sessions.
            let mut registered = std::collections::BTreeSet::from([peer_id]);
            for peer in &request.peers {
                registered.insert(exact_peer_id(peer)?);
            }
            // Loro operations are `(peer, counter)` pairs with no signature, so bytes naming a peer
            // this client never registered would let it mint a conflicting operation under an OpID
            // another replica already holds and diverge them permanently.
            let contributed = VERIFY_BASE
                .with_borrow_mut(|base| base.contributed_peers(candidate))
                .map_err(|error| error.to_string())?;
            return Ok(!contributed.is_empty()
                && contributed.contains(&peer_id)
                && contributed
                    .iter()
                    .all(|peer| *peer != SEED_PEER && registered.contains(peer)));
        }
    }
    #[cfg(not(feature = "scalar"))]
    return Ok(false);
    #[cfg(feature = "scalar")]
    {
        let doc = VERIFY_BASE.with_borrow(LoroDoc::fork);
        let version = doc.oplog_vv();
        let seed = request
            .intent
            .get("seed")
            .map(serde_json::to_string)
            .transpose()
            .map_err(|error| error.to_string())?
            .or(request.seed);
        if let Some(seed) = seed.as_deref() {
            doc.set_peer_id(SEED_PEER)
                .map_err(|error| error.to_string())?;
            apply_seed(&doc, &request.kind, seed)?;
        }
        let peer_id = exact_peer_id(&request.peer_id)?;
        if peer_id == SEED_PEER {
            return Ok(false);
        }
        doc.set_peer_id(peer_id)
            .map_err(|error| error.to_string())?;
        apply_intent(&doc, &request.kind, &request.intent)?;
        doc.commit();
        let expected = doc
            .export(ExportMode::updates(&version))
            .map_err(|error| error.to_string())?;
        Ok(expected == candidate)
    }
}

#[cfg(any(feature = "scalar", feature = "verify"))]
fn exact_peer_id(value: &str) -> Result<u64, String> {
    if value.is_empty() || (value.len() > 1 && value.starts_with('0')) {
        return Err("peerId must be an exact unsigned decimal string".to_owned());
    }
    value
        .parse::<u64>()
        .map_err(|_| "peerId must be an exact unsigned decimal string".to_owned())
}

/// Materialize the verifier's imported causal base as compact JSON. This is a read-boundary helper:
/// it stores no projection and its output is valid only until the next export/materialization.
/// `kind` is UTF-8 `text`, `count`, `set`, or `loro`.
///
/// # Safety
///
/// `pointer..pointer + len` must be readable linear memory owned by this instance.
#[unsafe(no_mangle)]
#[cfg(any(feature = "scalar", feature = "loro"))]
pub unsafe extern "C" fn materialize_json(pointer: *const u8, len: usize) -> i32 {
    let result = (|| -> Result<Vec<u8>, String> {
        if len == 0 || pointer.is_null() {
            return Err("CRDT materialization kind is empty".to_owned());
        }
        // SAFETY: upheld by the exported ABI contract above.
        let kind = unsafe { std::slice::from_raw_parts(pointer, len) };
        let kind = std::str::from_utf8(kind).map_err(|error| error.to_string())?;
        let json = VERIFY_BASE.with_borrow(|doc| {
            Ok(match kind {
                #[cfg(feature = "scalar")]
                "text" => JsonValue::String(match doc.get_map(ROOT).get_(FIELD_VALUE) {
                    Some(ValueOrHandler::Handler(Handler::Text(text))) => text.to_string(),
                    _ => String::new(),
                }),
                #[cfg(feature = "scalar")]
                "count" => {
                    serde_json::Number::from_f64(match doc.get_map(ROOT).get_(FIELD_VALUE) {
                        Some(ValueOrHandler::Handler(Handler::Counter(counter))) => {
                            counter.get_value().into_double().unwrap_or(0.0)
                        }
                        _ => 0.0,
                    })
                    .map(JsonValue::Number)
                    .ok_or_else(|| "CRDT counter is not finite".to_owned())?
                }
                #[cfg(feature = "scalar")]
                "set" => materialize_set(doc)?,
                #[cfg(feature = "loro")]
                "loro" => loro_to_json(&doc.get_deep_value())?,
                _ => return Err("CRDT materialization kind is invalid".to_owned()),
            })
        })?;
        serde_json::to_vec(&json).map_err(|error| error.to_string())
    })();
    match result {
        Ok(bytes) => {
            OUTPUT.with_borrow_mut(|output| *output = bytes);
            0
        }
        Err(error) => error_write(error),
    }
}

#[cfg(feature = "scalar")]
fn apply_seed(doc: &LoroDoc, kind: &VerifyKind, seed: &str) -> Result<(), String> {
    let seed = serde_json::from_str::<JsonValue>(seed).map_err(|error| error.to_string())?;
    let root = doc.get_map(ROOT);
    match kind {
        VerifyKind::Text => {
            if let Some(text) = seed.as_str().filter(|text| !text.is_empty()) {
                root.ensure_mergeable_text(FIELD_VALUE)
                    .map_err(|error| error.to_string())?
                    .insert_unicode(0, text)
                    .map_err(|error| error.to_string())?;
            }
        }
        VerifyKind::Count => {
            if let Some(value) = seed.as_f64().filter(|value| *value != 0.0) {
                let counter = root
                    .ensure_mergeable_counter(FIELD_VALUE)
                    .map_err(|error| error.to_string())?;
                if value > 0.0 {
                    counter
                        .increment(value)
                        .map_err(|error| error.to_string())?;
                } else {
                    counter
                        .decrement(-value)
                        .map_err(|error| error.to_string())?;
                }
            }
        }
        VerifyKind::Set => {
            let Some(members) = seed.as_array() else {
                return Err("set seed must be a JSON array".to_owned());
            };
            let set = root
                .ensure_mergeable_map(FIELD_VALUE)
                .map_err(|error| error.to_string())?;
            set.insert(SET_MARKER, true)
                .map_err(|error| error.to_string())?;
            for member in members {
                set.insert(&set_member_key(member)?, json_to_loro(member)?)
                    .map_err(|error| error.to_string())?;
            }
        }
        VerifyKind::Loro => {
            let JsonValue::Object(entries) = seed else {
                return Err("loro initial value must be a JSON object".to_owned());
            };
            for (key, value) in entries {
                root.insert(&key, json_to_loro(&value)?)
                    .map_err(|error| error.to_string())?;
            }
        }
    }
    doc.commit();
    Ok(())
}

#[cfg(feature = "scalar")]
fn apply_intent(doc: &LoroDoc, kind: &VerifyKind, intent: &JsonValue) -> Result<(), String> {
    let root = doc.get_map(ROOT);
    match kind {
        VerifyKind::Text => {
            let index = intent
                .get("index")
                .and_then(JsonValue::as_u64)
                .ok_or_else(|| "text intent missing index".to_owned())?;
            let delete = intent
                .get("delete")
                .and_then(JsonValue::as_u64)
                .ok_or_else(|| "text intent missing delete".to_owned())?;
            let insert = intent
                .get("insert")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| "text intent missing insert".to_owned())?;
            let text = root
                .ensure_mergeable_text(FIELD_VALUE)
                .map_err(|error| error.to_string())?;
            if delete > 0 {
                text.delete_unicode(index as usize, delete as usize)
                    .map_err(|error| error.to_string())?;
            }
            if !insert.is_empty() {
                text.insert_unicode(index as usize, insert)
                    .map_err(|error| error.to_string())?;
            }
        }
        VerifyKind::Count => {
            let delta = intent
                .get("delta")
                .and_then(JsonValue::as_f64)
                .filter(|delta| delta.is_finite())
                .ok_or_else(|| "count intent needs a finite delta".to_owned())?;
            let counter = root
                .ensure_mergeable_counter(FIELD_VALUE)
                .map_err(|error| error.to_string())?;
            if delta > 0.0 {
                counter
                    .increment(delta)
                    .map_err(|error| error.to_string())?;
            } else if delta < 0.0 {
                counter
                    .decrement(-delta)
                    .map_err(|error| error.to_string())?;
            }
        }
        VerifyKind::Set => {
            let value = intent
                .get("value")
                .ok_or_else(|| "set intent missing value".to_owned())?;
            let set = root
                .ensure_mergeable_map(FIELD_VALUE)
                .map_err(|error| error.to_string())?;
            set.insert(SET_MARKER, true)
                .map_err(|error| error.to_string())?;
            let key = set_member_key(value)?;
            match intent.get("op").and_then(JsonValue::as_str) {
                Some("add") => set
                    .insert(&key, json_to_loro(value)?)
                    .map_err(|error| error.to_string())?,
                Some("delete") => set.delete(&key).map_err(|error| error.to_string())?,
                _ => return Err("set intent op must be add or delete".to_owned()),
            }
        }
        VerifyKind::Loro => return Err("loro verification is handled by updateHash".to_owned()),
    }
    Ok(())
}

#[cfg(feature = "scalar")]
fn json_to_loro(value: &JsonValue) -> Result<LoroValue, String> {
    Ok(match value {
        JsonValue::Null => LoroValue::Null,
        JsonValue::Bool(value) => LoroValue::Bool(*value),
        JsonValue::String(value) => LoroValue::String(value.clone().into()),
        JsonValue::Number(value) => value
            .as_i64()
            .map(LoroValue::I64)
            .or_else(|| value.as_f64().map(LoroValue::Double))
            .ok_or_else(|| "JSON number is not representable in Loro".to_owned())?,
        JsonValue::Array(_) | JsonValue::Object(_) => {
            let mut map = std::collections::HashMap::new();
            map.insert(
                JSON_LEAF.to_owned(),
                LoroValue::String(canonical_json(value)?.into()),
            );
            LoroValue::from(map)
        }
    })
}

#[cfg(feature = "scalar")]
fn set_member_key(value: &JsonValue) -> Result<String, String> {
    Ok(format!(
        "sha256:{}",
        hex(&Sha256::digest(canonical_json(value)?.as_bytes()))
    ))
}

#[cfg(feature = "scalar")]
fn canonical_json(value: &JsonValue) -> Result<String, String> {
    fn sort(value: &JsonValue) -> JsonValue {
        match value {
            JsonValue::Array(values) => JsonValue::Array(values.iter().map(sort).collect()),
            JsonValue::Object(values) => {
                let mut sorted = std::collections::BTreeMap::new();
                for (key, value) in values {
                    sorted.insert(key.clone(), sort(value));
                }
                JsonValue::Object(sorted.into_iter().collect())
            }
            value => value.clone(),
        }
    }
    serde_json::to_string(&sort(value)).map_err(|error| error.to_string())
}

#[cfg(any(feature = "scalar", feature = "verify"))]
fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut result = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        result.push(DIGITS[(byte >> 4) as usize] as char);
        result.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    result
}

#[cfg(feature = "scalar")]
fn materialize_set(doc: &LoroDoc) -> Result<JsonValue, String> {
    let value = doc.get_map(ROOT).get_(FIELD_VALUE);
    let Some(ValueOrHandler::Handler(Handler::Map(set))) = value else {
        return Ok(JsonValue::Array(Vec::new()));
    };
    loro_to_json(&set.get_deep_value()).and_then(|value| match value {
        JsonValue::Object(entries) => Ok(JsonValue::Array(
            entries
                .into_iter()
                .filter(|(key, _)| key != SET_MARKER)
                .map(|(_, value)| value)
                .collect(),
        )),
        _ => Err("CRDT set container is not a map".to_owned()),
    })
}

#[cfg(any(feature = "scalar", feature = "loro"))]
fn loro_to_json(value: &LoroValue) -> Result<JsonValue, String> {
    Ok(match value {
        LoroValue::Bool(value) => JsonValue::Bool(*value),
        LoroValue::I64(value) => JsonValue::Number((*value).into()),
        LoroValue::Double(value) => serde_json::Number::from_f64(*value)
            .map(JsonValue::Number)
            .ok_or_else(|| "Loro number is not finite".to_owned())?,
        LoroValue::String(value) => JsonValue::String(value.to_string()),
        LoroValue::List(values) => JsonValue::Array(
            values
                .iter()
                .map(loro_to_json)
                .collect::<Result<Vec<_>, _>>()?,
        ),
        LoroValue::Map(entries) => {
            if let Some(LoroValue::String(json)) = entries.get(JSON_LEAF) {
                serde_json::from_str(json.as_str()).map_err(|error| error.to_string())?
            } else {
                JsonValue::Object(
                    entries
                        .iter()
                        .map(|(key, value)| Ok((key.clone(), loro_to_json(value)?)))
                        .collect::<Result<serde_json::Map<_, _>, String>>()?,
                )
            }
        }
        LoroValue::Null | LoroValue::Binary(_) | LoroValue::Container(_) => JsonValue::Null,
    })
}

/// Export the verifier's own causal base as one bounded history-preserving update, so a caller that
/// has already imported a checkpoint and its tail can fold them without a second pass over the log.
#[unsafe(no_mangle)]
#[cfg(all(feature = "verify", not(any(feature = "scalar", feature = "loro"))))]
pub extern "C" fn snapshot_export(max_len: usize) -> i32 {
    OUTPUT.with_borrow_mut(Vec::clear);
    match VERIFY_BASE.with_borrow(|compactor| compactor.encode_bounded(max_len)) {
        Ok(update) => {
            OUTPUT.with_borrow_mut(|output| *output = update);
            0
        }
        Err(error) => error_write(error),
    }
}

/// Export the verifier's own causal base as one bounded history-preserving update, so a caller that
/// has already imported a checkpoint and its tail can fold them without a second pass over the log.
#[unsafe(no_mangle)]
#[cfg(feature = "scalar")]
pub extern "C" fn snapshot_export(max_len: usize) -> i32 {
    OUTPUT.with_borrow_mut(Vec::clear);
    let empty = LoroDoc::new().oplog_vv();
    match VERIFY_BASE.with_borrow(|doc| doc.export(ExportMode::updates(&empty))) {
        Ok(update) if update.len() <= max_len => {
            OUTPUT.with_borrow_mut(|output| *output = update);
            0
        }
        Ok(_) => error_write("Loro checkpoint exceeds its bounded export"),
        Err(error) => error_write(error),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn output_pointer() -> *const u8 {
    OUTPUT.with_borrow(Vec::as_ptr)
}

#[unsafe(no_mangle)]
pub extern "C" fn output_len() -> usize {
    OUTPUT.with_borrow(Vec::len)
}

#[unsafe(no_mangle)]
pub extern "C" fn error_pointer() -> *const u8 {
    ERROR.with_borrow(Vec::as_ptr)
}

#[unsafe(no_mangle)]
pub extern "C" fn error_len() -> usize {
    ERROR.with_borrow(Vec::len)
}

#[cfg(test)]
mod tests {
    use super::{
        intent_verify, materialize_json, output_len, output_pointer, verify_base_import,
        verify_reset, FIELD_VALUE, ROOT, SEED_PEER,
    };
    use convex_loro::hosted_state::{ExportMode, LoroDoc};
    use convex_loro::{Compactor, CompactorError};
    use sha2::Digest;

    fn base_import(bytes: &[u8]) -> i32 {
        // SAFETY: the slice remains readable for the duration of this ABI call.
        unsafe { verify_base_import(bytes.as_ptr(), bytes.len()) }
    }

    fn materialize(kind: &str) -> serde_json::Value {
        // SAFETY: the string bytes remain readable for the duration of this ABI call.
        assert_eq!(unsafe { materialize_json(kind.as_ptr(), kind.len()) }, 0);
        // SAFETY: a successful ABI call owns this exact output range until the next export.
        let bytes = unsafe { std::slice::from_raw_parts(output_pointer(), output_len()) };
        serde_json::from_slice(bytes).expect("decode materialized JSON")
    }

    fn compact(checkpoint: &[u8], tail: &[Vec<u8>]) -> Vec<u8> {
        let mut compactor = Compactor::new();
        compactor.decode(checkpoint).unwrap();
        for update in tail {
            compactor.decode(update).unwrap();
        }
        compactor.encode_bounded(usize::MAX).unwrap()
    }

    #[test]
    fn snapshot_and_tail_compact_to_the_same_document() {
        let source = LoroDoc::new();
        let text = source.get_text("body");
        text.insert(0, "server").unwrap();
        let checkpoint = source.export(ExportMode::snapshot()).unwrap();
        let version = source.oplog_vv();
        text.insert(6, " owned").unwrap();
        let tail = source.export(ExportMode::updates(&version)).unwrap();

        let snapshot = compact(&checkpoint, &[tail]);

        let restored = LoroDoc::new();
        restored.import(&snapshot).unwrap();
        assert_eq!(restored.get_text("body").to_string(), "server owned");
    }

    #[test]
    fn independently_paged_tail_updates_import_in_order() {
        let source = LoroDoc::new();
        let text = source.get_text("body");
        let checkpoint = source.export(ExportMode::snapshot()).unwrap();
        let mut version = source.oplog_vv();
        let mut tail = Vec::new();
        for index in 0..20 {
            text.insert(index, "x").unwrap();
            tail.push(source.export(ExportMode::updates(&version)).unwrap());
            version = source.oplog_vv();
        }

        let mut compactor = Compactor::new();
        compactor.decode(&checkpoint).unwrap();
        for page in tail.chunks(3) {
            for update in page {
                compactor.decode(update).unwrap();
            }
        }
        let snapshot = compactor.encode_bounded(usize::MAX).unwrap();

        let restored = LoroDoc::new();
        restored.import(&snapshot).unwrap();
        assert_eq!(restored.get_text("body").to_string(), "x".repeat(20));
    }

    #[test]
    fn all_loro_container_operations_survive_oplog_compaction() {
        let source = LoroDoc::new();
        source.get_text("text").insert(0, "rich text").unwrap();
        source.get_list("list").insert(0, "item").unwrap();
        source.get_map("map").insert("key", "value").unwrap();
        source
            .get_movable_list("movable")
            .insert(0, "move me")
            .unwrap();
        source.get_counter("counter").increment(3.5).unwrap();
        source.get_tree("tree").create(None.into()).unwrap();

        let checkpoint = source.export(ExportMode::snapshot()).unwrap();
        let update = compact(&checkpoint, &[]);
        let restored = LoroDoc::new();
        restored.import(&update).unwrap();

        assert_eq!(restored.get_deep_value(), source.get_deep_value());
    }

    #[test]
    fn empty_snapshot_matches_the_server_genesis_blob() {
        let bytes = LoroDoc::new().export(ExportMode::snapshot()).unwrap();
        assert_eq!(
            bytes,
            [
                108, 111, 114, 111, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 83, 46, 12, 252, 0, 3, 47,
                0, 0, 0, 76, 79, 82, 79, 0, 0, 0, 2, 0, 118, 118, 0, 0, 0, 1, 0, 2, 0, 231, 98,
                201, 108, 1, 0, 0, 0, 5, 0, 0, 0, 2, 0, 102, 114, 0, 2, 0, 118, 118, 219, 216, 201,
                200, 22, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            ]
        );
    }

    #[test]
    fn rejected_update_does_not_leave_pending_history_behind() {
        let source = LoroDoc::new();
        let text = source.get_text("body");
        let empty_version = source.oplog_vv();
        text.insert(0, "first").unwrap();
        let first_version = source.oplog_vv();
        let first = source.export(ExportMode::updates(&empty_version)).unwrap();
        text.insert(5, " second").unwrap();
        let second = source.export(ExportMode::updates(&first_version)).unwrap();

        let mut compactor = Compactor::new();
        let empty = compactor.encode_bounded(usize::MAX).unwrap();
        assert_eq!(
            compactor.decode(&second),
            Err(CompactorError::MissingHistory)
        );
        assert_eq!(compactor.encode_bounded(usize::MAX).unwrap(), empty);

        compactor.decode(&first).unwrap();
        compactor.decode(&second).unwrap();
        let restored = LoroDoc::new();
        restored
            .import(&compactor.encode_bounded(usize::MAX).unwrap())
            .unwrap();
        assert_eq!(restored.get_text("body").to_string(), "first second");
    }

    #[test]
    fn bounded_export_rejects_an_update_before_retaining_it() {
        let source = LoroDoc::new();
        source.get_text("body").insert(0, "too large").unwrap();
        let checkpoint = source.export(ExportMode::snapshot()).unwrap();
        let mut compactor = Compactor::new();
        compactor.decode(&checkpoint).unwrap();

        assert_eq!(
            compactor.encode_bounded(1),
            Err(CompactorError::OutputTooLarge)
        );
    }

    #[test]
    fn compacted_history_merges_concurrent_reordered_duplicate_and_stale_updates() {
        let source = LoroDoc::new();
        source.set_peer_id(1).unwrap();
        source.get_map("state").insert("base", true).unwrap();
        source.commit();
        let checkpoint = source.export(ExportMode::snapshot()).unwrap();
        let base_version = source.oplog_vv();

        let compacted_peer = LoroDoc::new();
        compacted_peer.import(&checkpoint).unwrap();
        compacted_peer.set_peer_id(2).unwrap();
        compacted_peer
            .get_map("state")
            .insert("compacted", true)
            .unwrap();
        compacted_peer.commit();
        let compacted_update = compacted_peer
            .export(ExportMode::updates(&base_version))
            .unwrap();

        let stale_peer = LoroDoc::new();
        stale_peer.import(&checkpoint).unwrap();
        stale_peer.set_peer_id(3).unwrap();
        stale_peer.get_map("state").insert("stale", true).unwrap();
        stale_peer.commit();
        let stale_update = stale_peer
            .export(ExportMode::updates(&base_version))
            .unwrap();

        let ordered_peer = LoroDoc::new();
        ordered_peer.import(&checkpoint).unwrap();
        ordered_peer.set_peer_id(4).unwrap();
        ordered_peer
            .get_map("state")
            .insert("ordered_first", true)
            .unwrap();
        ordered_peer.commit();
        let first_update = ordered_peer
            .export(ExportMode::updates(&base_version))
            .unwrap();
        let first_version = ordered_peer.oplog_vv();
        ordered_peer
            .get_map("state")
            .insert("ordered_second", true)
            .unwrap();
        ordered_peer.commit();
        let second_update = ordered_peer
            .export(ExportMode::updates(&first_version))
            .unwrap();

        let mut compactor = Compactor::new();
        compactor.decode(&checkpoint).unwrap();
        compactor.decode(&compacted_update).unwrap();

        let restored = LoroDoc::new();
        restored
            .import(&compactor.encode_bounded(usize::MAX).unwrap())
            .unwrap();
        restored.import(&second_update).unwrap();
        restored.import(&stale_update).unwrap();
        restored.import(&first_update).unwrap();
        restored.import(&stale_update).unwrap();

        let state = restored.get_map("state");
        assert!(state.get("base").is_some());
        assert!(state.get("compacted").is_some());
        assert!(state.get("stale").is_some());
        assert!(state.get("ordered_first").is_some());
        assert!(state.get("ordered_second").is_some());
    }

    #[test]
    fn input_allocation_uses_the_same_layout_for_alloc_and_free() {
        let len = 257;
        let pointer = super::input_alloc(len);
        assert!(!pointer.is_null());
        // SAFETY: `pointer` names the writable `len`-byte allocation returned above.
        unsafe { pointer.write_bytes(0xa5, len) };
        // SAFETY: the pointer and exact allocation length came from `input_alloc`.
        unsafe { super::input_free(pointer, len) };
    }

    #[test]
    fn verifier_imports_many_paged_updates_without_replaying_the_base() {
        let source = LoroDoc::new();
        source.set_peer_id(7).expect("set source peer");
        let text = source
            .get_map(ROOT)
            .ensure_mergeable_text(FIELD_VALUE)
            .expect("text");
        let checkpoint = source
            .export(ExportMode::snapshot())
            .expect("export checkpoint");
        verify_reset();
        assert_eq!(base_import(&checkpoint), 0);
        let mut version = source.oplog_vv();
        for index in 0..128 {
            text.insert_unicode(index, "x").expect("append text");
            source.commit();
            let update = source
                .export(ExportMode::updates(&version))
                .expect("export page");
            assert_eq!(base_import(&update), 0);
            version = source.oplog_vv();
        }
        assert_eq!(materialize("text"), serde_json::json!("x".repeat(128)));
    }

    #[test]
    fn verifier_reset_isolates_the_next_causal_base() {
        let source = LoroDoc::new();
        source.set_peer_id(7).expect("set source peer");
        let version = source.oplog_vv();
        source
            .get_map(ROOT)
            .ensure_mergeable_text(FIELD_VALUE)
            .expect("create text")
            .insert_unicode(0, "retained")
            .expect("write text");
        source.commit();
        let update = source
            .export(ExportMode::updates(&version))
            .expect("export update");
        verify_reset();
        assert_eq!(base_import(&update), 0);
        assert_eq!(materialize("text"), serde_json::json!("retained"));
        verify_reset();
        assert_eq!(materialize("text"), serde_json::json!(""));
    }

    #[test]
    fn failed_base_import_preserves_the_prior_materialized_value() {
        let source = LoroDoc::new();
        source.set_peer_id(7).expect("set source peer");
        let version = source.oplog_vv();
        let text = source
            .get_map(ROOT)
            .ensure_mergeable_text(FIELD_VALUE)
            .expect("text");
        text.insert_unicode(0, "stable").expect("write text");
        source.commit();
        let valid = source
            .export(ExportMode::updates(&version))
            .expect("export valid update");
        verify_reset();
        assert_eq!(base_import(&valid), 0);
        let mut invalid = valid.clone();
        invalid.pop();
        assert_eq!(base_import(&invalid), -1);
        assert_eq!(materialize("text"), serde_json::json!("stable"));
    }

    #[test]
    fn scalar_intent_verification_forks_without_mutating_the_base() {
        let base = LoroDoc::new();
        base.set_peer_id(7).expect("set base peer");
        base.get_map(ROOT)
            .ensure_mergeable_text(FIELD_VALUE)
            .expect("create text")
            .insert_unicode(0, "base")
            .expect("write base text");
        base.commit();
        let checkpoint = base
            .export(ExportMode::snapshot())
            .expect("export base checkpoint");
        let authored = LoroDoc::new();
        authored
            .import(&checkpoint)
            .expect("import base checkpoint");
        let version = authored.oplog_vv();
        authored.set_peer_id(42).expect("set intent peer");
        authored
            .get_map(ROOT)
            .ensure_mergeable_text(FIELD_VALUE)
            .expect("reuse text")
            .insert_unicode(4, "!")
            .expect("apply intent");
        authored.commit();
        let candidate = authored
            .export(ExportMode::updates(&version))
            .expect("export candidate");
        let request = serde_json::json!({
            "kind": "text",
            "peerId": "42",
            "intent": { "index": 4, "delete": 0, "insert": "!" },
        })
        .to_string();

        verify_reset();
        assert_eq!(base_import(&checkpoint), 0);
        assert_eq!(
            unsafe {
                intent_verify(
                    request.as_ptr(),
                    request.len(),
                    candidate.as_ptr(),
                    candidate.len(),
                )
            },
            1
        );
        assert_eq!(materialize("text"), serde_json::json!("base"));
    }

    #[test]
    fn materialization_reads_the_persistent_loro_document() {
        let source = LoroDoc::new();
        source.set_peer_id(7).expect("set source peer");
        let root = source.get_map(ROOT);
        root.ensure_mergeable_text(FIELD_VALUE)
            .expect("create text")
            .insert_unicode(0, "text")
            .expect("write text");
        source.commit();
        let snapshot = source
            .export(ExportMode::snapshot())
            .expect("export snapshot");
        verify_reset();
        assert_eq!(base_import(&snapshot), 0);
        assert_eq!(materialize("text"), serde_json::json!("text"));
    }

    #[test]
    fn verifier_accepts_only_the_seeded_canonical_text_update() {
        let authored = LoroDoc::new();
        let version = authored.oplog_vv();
        authored.set_peer_id(SEED_PEER).expect("set seed peer");
        authored
            .get_map(ROOT)
            .ensure_mergeable_text(FIELD_VALUE)
            .expect("create text")
            .insert_unicode(0, "base")
            .expect("seed text");
        authored.set_peer_id(42).expect("set intent peer");
        authored
            .get_map(ROOT)
            .ensure_mergeable_text(FIELD_VALUE)
            .expect("reuse text")
            .insert_unicode(4, "!")
            .expect("apply text intent");
        authored.commit();
        let candidate = authored
            .export(ExportMode::updates(&version))
            .expect("export candidate");
        let request = serde_json::json!({
            "kind": "text",
            "peerId": "42",
            "seed": "\"base\"",
            "intent": { "index": 4, "delete": 0, "insert": "!" },
        })
        .to_string();

        verify_reset();
        let valid = unsafe {
            intent_verify(
                request.as_ptr(),
                request.len(),
                candidate.as_ptr(),
                candidate.len(),
            )
        };
        assert_eq!(valid, 1);

        let invalid = unsafe {
            intent_verify(
                request.as_ptr(),
                request.len(),
                candidate.as_ptr(),
                candidate.len() - 1,
            )
        };
        assert_eq!(invalid, 0);
    }

    #[test]
    fn loro_verifier_rejects_a_hashed_update_from_another_peer() {
        let authored = LoroDoc::new();
        let version = authored.oplog_vv();
        authored.set_peer_id(41).expect("set authored peer");
        authored
            .get_map(ROOT)
            .insert("owned", true)
            .expect("write map");
        authored.commit();
        let candidate = authored
            .export(ExportMode::updates(&version))
            .expect("export candidate");
        let request = serde_json::json!({
            "kind": "loro",
            "peerId": "42",
            "intent": { "op": "apply", "updateHash": super::hex(&sha2::Sha256::digest(&candidate)) },
        })
        .to_string();

        verify_reset();
        let valid = unsafe {
            intent_verify(
                request.as_ptr(),
                request.len(),
                candidate.as_ptr(),
                candidate.len(),
            )
        };
        assert_eq!(valid, 0);
    }

    #[test]
    fn scalar_verifier_accepts_the_canonical_loro_initializer() {
        let authored = LoroDoc::new();
        let version = authored.oplog_vv();
        authored.set_peer_id(SEED_PEER).expect("set seed peer");
        super::apply_seed(&authored, &super::VerifyKind::Loro, r#"{"title":"seed"}"#)
            .expect("seed Loro value");
        let candidate = authored
            .export(ExportMode::updates(&version))
            .expect("export initializer");
        let request = serde_json::json!({
            "kind": "loro",
            "peerId": SEED_PEER.to_string(),
            "intent": { "op": "initialize", "value": { "title": "seed" } },
        })
        .to_string();

        verify_reset();
        let valid = unsafe {
            intent_verify(
                request.as_ptr(),
                request.len(),
                candidate.as_ptr(),
                candidate.len(),
            )
        };
        assert_eq!(valid, 1);
    }

    /// The fold re-encodes a field's whole history into every checkpoint it writes, so its output
    /// tracks the causal bytes it read rather than the value those bytes describe. A tail well
    /// inside the server's own bounds — effects under the 1 MiB payload cap, summing under the
    /// 12 MiB verification bound, against no prior checkpoint — therefore folds straight past a
    /// replica bound of 8 MiB on a field's very first fold. The band needs no oversized checkpoint
    /// to seed it, which is why a replica bound below the server's own input bound is reachable
    /// rather than merely arithmetically possible.
    #[test]
    fn a_legal_effect_tail_folds_past_a_smaller_replica_bound() {
        const MAX_PAYLOAD_BYTES: usize = 1024 * 1024;
        const MAX_VERIFY_BYTES: usize = 12 * 1024 * 1024;
        const SMALLER_REPLICA_BOUND: usize = 8 * 1024 * 1024;

        let source = LoroDoc::new();
        let text = source.get_text("body");
        let mut version = source.oplog_vv();
        let mut tail: Vec<Vec<u8>> = Vec::new();
        let mut at = 0;
        for round in 0..12u32 {
            let block: String = (0..786_432u32)
                .map(|index| char::from(b'a' + ((round * 7 + index) % 26) as u8))
                .collect();
            text.insert(at, &block).unwrap();
            at += block.chars().count();
            source.commit();
            let update = source.export(ExportMode::updates(&version)).unwrap();
            version = source.oplog_vv();
            assert!(update.len() <= MAX_PAYLOAD_BYTES);
            tail.push(update);
        }
        let tail_bytes = tail.iter().map(Vec::len).sum::<usize>();
        assert!(tail_bytes <= MAX_VERIFY_BYTES);

        let mut compactor = Compactor::new();
        for update in &tail {
            compactor.decode(update).unwrap();
        }
        let folded = compactor.encode_bounded(MAX_VERIFY_BYTES).unwrap();

        assert!(folded.len() > SMALLER_REPLICA_BOUND);
    }
}
