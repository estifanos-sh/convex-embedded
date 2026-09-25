//! Drawn values of every declared type and call, and the echo the cross-language parity reads
//! them back through.

#[cfg(not(target_arch = "wasm32"))]
use hegel::generators::{self as gs, IntegerGenerator};

use crate::call::types;
use crate::{HostCall, Reader, Refusal, RemoteCall, StoreCall, Writer};

/// How many items a drawn list or map holds.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn count() -> IntegerGenerator<usize> {
    gs::integers::<usize>().max_value(3)
}

/// One whole call message: a store call or a remote one.
#[derive(Clone, Debug, PartialEq)]
pub enum Call {
    Store(Box<StoreCall>),
    Remote(RemoteCall),
}

impl Call {
    pub fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut input = Reader::new(bytes);
        let op = input.u64()?;
        let call = match StoreCall::read(op, &mut input)? {
            Some(call) => Self::Store(Box::new(call)),
            None => Self::Remote(RemoteCall::read(op, &mut input)?.ok_or(Refusal {
                at: 0,
                expected: "a declared operation",
            })?),
        };
        input.finish()?;
        Ok(call)
    }

    #[must_use]
    pub fn bytes(&self) -> Vec<u8> {
        let mut out = Writer::new();
        match self {
            Self::Store(call) => call.encode(&mut out),
            Self::Remote(call) => call.encode(&mut out),
        }
        out.finish()
    }
}

fn host(bytes: &[u8]) -> Result<HostCall, Refusal> {
    let mut input = Reader::new(bytes);
    let op = input.u64()?;
    let call = HostCall::read(op, &mut input)?.ok_or(Refusal {
        at: 0,
        expected: "a declared host operation",
    })?;
    input.finish()?;
    Ok(call)
}

fn encoded<T: std::fmt::Debug>(value: &T, encode: fn(&T, &mut Writer)) -> (Vec<u8>, String) {
    let mut out = Writer::new();
    encode(value, &mut out);
    (out.finish(), format!("{value:?}"))
}

macro_rules! testkit {
    ($($name:ident),*) => {
        /// Every declared type's name, then the three call enums'.
        pub const TYPES: &[&str] = &[$(stringify!($name),)* "StoreCall", "RemoteCall", "HostCall"];

        /// A drawn value of the type `name` names: its encoding and its debug form.
        #[cfg(not(target_arch = "wasm32"))]
        #[must_use]
        pub fn draw(tc: &hegel::TestCase, name: &str) -> Option<(Vec<u8>, String)> {
            Some(match name {
                $(stringify!($name) => encoded(&crate::$name::draw(tc), crate::$name::encode),)*
                "StoreCall" => encoded(&StoreCall::draw(tc), StoreCall::encode),
                "RemoteCall" => encoded(&RemoteCall::draw(tc), RemoteCall::encode),
                "HostCall" => encoded(&HostCall::draw(tc), HostCall::encode),
                _ => return None,
            })
        }

        /// The value of the type `name` names that `bytes` encodes, encoded again, with its debug
        /// form; a call is read as a whole message. `None` when `name` names nothing declared, or
        /// a call of the other kind.
        pub fn echo(name: &str, bytes: &[u8]) -> Result<Option<(Vec<u8>, String)>, Refusal> {
            let mut input = Reader::new(bytes);
            let echoed = match name {
                $(stringify!($name) => {
                    encoded(&crate::$name::decode(&mut input)?, crate::$name::encode)
                })*
                "StoreCall" | "RemoteCall" => {
                    let call = Call::decode(bytes)?;
                    let debug = match &call {
                        Call::Store(call) if name == "StoreCall" => format!("{call:?}"),
                        Call::Remote(call) if name == "RemoteCall" => format!("{call:?}"),
                        _ => return Ok(None),
                    };
                    return Ok(Some((call.bytes(), debug)));
                }
                "HostCall" => return Ok(Some(encoded(&host(bytes)?, HostCall::encode))),
                _ => return Ok(None),
            };
            input.finish()?;
            Ok(Some(echoed))
        }
    };
}

types!(testkit);
