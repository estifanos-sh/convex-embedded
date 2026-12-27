//! docs/spec/runtime/value.yaml, Json

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use value::Value;

pub(super) const PENDING: &str = "a settled value holds a pending commit timestamp";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tagged {
    Integer,
    Float,
    Bytes,
    CommitTs,
}

impl Tagged {
    pub(super) fn decode(key: &str) -> Option<Self> {
        match key {
            "$integer" => Some(Self::Integer),
            "$float" => Some(Self::Float),
            "$bytes" => Some(Self::Bytes),
            "$commitTs" => Some(Self::CommitTs),
            _ => None,
        }
    }

    pub(super) fn string(self, text: &str) -> Option<Result<Value, &'static str>> {
        match self {
            Self::Integer => {
                Some(Self::eight(text).map(|bytes| Value::Int64(i64::from_le_bytes(bytes))))
            }
            Self::Float => {
                Some(Self::eight(text).map(|bytes| Value::Float64(f64::from_le_bytes(bytes))))
            }
            Self::Bytes => Some(
                STANDARD
                    .decode(text)
                    .map(Value::Bytes)
                    .map_err(|_| "bytes are not base64"),
            ),
            Self::CommitTs => None,
        }
    }

    fn eight(text: &str) -> Result<[u8; 8], &'static str> {
        let mut out = [0_u8; 9];
        (STANDARD.decode_slice(text, &mut out).ok())
            .filter(|&len| len == 8)
            .and_then(|_| out.first_chunk::<8>().copied())
            .ok_or("a tagged number is not eight base64 bytes")
    }
}
