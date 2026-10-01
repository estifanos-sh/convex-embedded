//! The laws every stored record's codec keeps, for one drawn value at a time.

use hegel::generators as gs;
use hegel::TestCase;
use storage::StorageError;

pub(crate) fn refused<T: std::fmt::Debug>(decoded: &Result<T, StorageError>) {
    assert!(
        matches!(decoded, Err(StorageError::Decode { .. })),
        "expected a decode refusal, got {decoded:?}"
    );
}

/// Holds the codec laws for one encoding: `decode` reads `encoded` back to `value`, refuses each
/// strict prefix, and reads a drawn garbling only as the value that encodes to it.
pub(crate) fn laws<T: PartialEq + std::fmt::Debug>(
    tc: &TestCase,
    value: &T,
    encoded: &[u8],
    decode: &dyn Fn(&[u8]) -> Result<T, StorageError>,
    encode: &dyn Fn(&T) -> Vec<u8>,
) {
    laws_by(tc, value, encoded, decode, encode, &|left, right| {
        left == right
    });
}

/// [`laws`] for a value whose type has no equality of its own: `same` says when two are equal.
pub(crate) fn laws_by<T: std::fmt::Debug>(
    tc: &TestCase,
    value: &T,
    encoded: &[u8],
    decode: &dyn Fn(&[u8]) -> Result<T, StorageError>,
    encode: &dyn Fn(&T) -> Vec<u8>,
    same: &dyn Fn(&T, &T) -> bool,
) {
    let read = decode(encoded).expect("an encoding decodes");
    assert!(same(&read, value), "{read:?} was encoded from {value:?}");
    for end in 0..encoded.len() {
        refused(&decode(&encoded[..end]));
    }
    let mut garbled = encoded.to_vec();
    if garbled.is_empty() || tc.draw(gs::booleans()) {
        garbled.push(tc.draw(gs::integers::<u8>()));
    } else {
        let at = tc.draw(gs::integers::<usize>().max_value(garbled.len() - 1));
        let byte = tc.draw(gs::integers::<u8>());
        tc.assume(garbled[at] != byte);
        garbled[at] = byte;
    }
    match decode(&garbled) {
        Ok(read) => assert_eq!(encode(&read), garbled),
        refusal => refused(&refusal),
    }
}
