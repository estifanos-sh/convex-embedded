use merge::bytes::{decode_hex, hex, write_varint, HexError, Reader, VarintError};

#[test]
fn hex_round_trips_every_byte() {
    let all: Vec<u8> = (0..=255).collect();
    let text = hex(&all);
    assert_eq!(text.len(), 512);
    assert_eq!(decode_hex(&text).expect("canonical"), all);
}

#[test]
fn hex_decoding_rejects_uppercase_and_odd_width() {
    assert_eq!(decode_hex("AB"), Err(HexError::NotCanonical));
    assert_eq!(decode_hex("abc"), Err(HexError::OddLength));
}

#[test]
fn varint_round_trips_and_stays_minimal() {
    for value in [0u64, 1, 127, 128, 16_383, 16_384, u64::from(u32::MAX)] {
        let mut bytes = Vec::new();
        write_varint(value, &mut bytes);
        assert_eq!(
            Reader::new(&bytes).vu32(),
            u32::try_from(value).map_err(|_| VarintError::Overflow)
        );
    }
}

#[test]
fn varint_rejects_a_redundant_continuation() {
    assert_eq!(
        Reader::new(&[0x80, 0x00]).vu32(),
        Err(VarintError::NonCanonical)
    );
}

#[test]
fn varint_separates_overflow_from_noncanonical() {
    assert_eq!(
        Reader::new(&[0xff, 0xff, 0xff, 0xff, 0x10]).vu32(),
        Err(VarintError::Overflow)
    );
    assert_eq!(
        Reader::new(&[0xff, 0xff, 0xff, 0xff, 0x90]).vu32(),
        Err(VarintError::NonCanonical)
    );
    assert_eq!(Reader::new(&[0x80]).vu32(), Err(VarintError::Truncated));
}
