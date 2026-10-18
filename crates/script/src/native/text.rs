//! Text encodings for the shim's `TextEncoder`, `TextDecoder`, `atob` and `btoa`, computed as
//! Convex's runtime computes them (`crates/isolate/src/ops/text.rs` in convex-backend): UTF-8 out
//! of a string whose lone surrogates became U+FFFD, every WHATWG encoding in through
//! `encoding_rs`, and base64 through the release Convex decodes with.
//!
//! A streaming decode keeps its `encoding_rs` decoder in an object of the engine's own class,
//! which owns it: the decoder is dropped when the shim's `TextDecoder` lets the object go.

use std::ffi::c_void;
use std::ptr;

use encoding_rs::{CoderResult, Decoder, DecoderResult, Encoding};

use crate::native::{Call, Entry, Fault};
use crate::sys::{self, JSClassDef, JSClassID, JSRuntime, JSValue};

/// What a decode answers for input it cannot decode, Convex's `TypeError` texts.
const MALFORMED: &str = "The encoded data is not valid";
const TOO_LARGE: &str = "Value too large to decode";

pub(crate) const ENTRIES: &[Entry] = &[
    Entry {
        name: c"encode",
        length: 1,
        native: encode,
    },
    Entry {
        name: c"into",
        length: 2,
        native: into,
    },
    Entry {
        name: c"label",
        length: 1,
        native: label,
    },
    Entry {
        name: c"decode",
        length: 4,
        native: decode,
    },
    Entry {
        name: c"decoder",
        length: 3,
        native: decoder,
    },
    Entry {
        name: c"stream",
        length: 3,
        native: stream,
    },
    Entry {
        name: c"atob",
        length: 1,
        native: atob,
    },
    Entry {
        name: c"btoa",
        length: 1,
        native: btoa,
    },
];

/// The class of the objects that hold a streaming decoder, registered with the engine's runtime
/// on the first streaming decode.
#[derive(Default)]
pub(crate) struct State {
    class: JSClassID,
}

/// What a streaming decode keeps between its calls.
struct Stream {
    decoder: Decoder,
    fatal: bool,
}

/// `encode(text)`: a `Uint8Array` of the text's UTF-8.
fn encode(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let text = string(call, 0)?;
    Ok(call.uint8(text.as_bytes()))
}

/// `into(text, space)`: `{ bytes, read, written }`, the longest prefix of whole characters whose
/// UTF-8 fits `space` bytes, the UTF-16 units it reads and the bytes it writes.
fn into(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let input = string(call, 0)?;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "Convex's `space as usize`: a saturating cast, NaN to zero"
    )]
    let space = call.number(1)? as usize;
    let (mut read, mut written) = (0usize, 0usize);
    for character in input.chars() {
        if written + character.len_utf8() > space {
            break;
        }
        read += character.len_utf16();
        written += character.len_utf8();
    }
    let bytes = input.as_bytes().get(..written).unwrap_or_default();
    let out = call.object();
    if out.is_exception() {
        return Err(Fault::Pending);
    }
    call.set(out, c"bytes", call.uint8(bytes));
    #[expect(
        clippy::cast_precision_loss,
        reason = "counts of a string's units, far below 2^53"
    )]
    let (read, written) = (read as f64, written as f64);
    call.set(out, c"read", JSValue::number(read));
    call.set(out, c"written", JSValue::number(written));
    Ok(out)
}

/// `label(label)`: the encoding's name, lowercased, or `null` for a label no encoding (but the
/// replacement one) answers to.
fn label(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let text = string(call, 0)?;
    Ok(match Encoding::for_label_no_replacement(text.as_bytes()) {
        Some(encoding) => call.string(&encoding.name().to_lowercase()),
        None => JSValue::NULL,
    })
}

/// `decode(bytes, encoding, fatal, ignoreBOM)`: the whole of `bytes` decoded; a `TypeError` where
/// a fatal decode meets malformed input.
fn decode(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let bytes = call.bytes(0)?;
    let label = string(call, 1)?;
    let Some(mut decoder) = fresh(&label, call.boolean(3)) else {
        return Err(invalid(&label));
    };
    let text = run(&mut decoder, call.boolean(2), bytes, true)?;
    Ok(call.string(&text))
}

/// `decoder(encoding, fatal, ignoreBOM)`: an object holding a streaming decoder.
fn decoder(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let label = string(call, 0)?;
    let Some(decoder) = fresh(&label, call.boolean(2)) else {
        return Err(invalid(&label));
    };
    let fatal = call.boolean(1);
    let class = class(call)?;
    // SAFETY: the context is live and the class is registered with its runtime.
    let object = unsafe { sys::JS_NewObjectClass(call.ctx, class) };
    if object.is_exception() {
        return Err(Fault::Pending);
    }
    let held = Box::into_raw(Box::new(Stream { decoder, fatal }));
    // SAFETY: `object` is a new object of the class, whose finalizer takes `held` back.
    unsafe { sys::JS_SetOpaque(object, held.cast::<c_void>()) };
    Ok(object)
}

/// `stream(bytes, decoder, stream)`: `bytes` decoded through the held decoder, the rest it keeps
/// for the next call while `stream`; a `TypeError` where a fatal decode meets malformed input.
fn stream(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let bytes = call.bytes(0)?;
    let class = class(call)?;
    // SAFETY: `arg(1)` is a live value; QuickJS answers the opaque only for an object of the class.
    let held = unsafe { sys::JS_GetOpaque(call.arg(1), class) };
    if held.is_null() {
        return Err(Fault::kind("not a TextDecoder resource"));
    }
    // SAFETY: the opaque is the `Stream` `decoder` boxed, alive while its object is, which the call
    // holds as an argument; no JavaScript runs while it is borrowed.
    let held = unsafe { &mut *held.cast::<Stream>() };
    let last = !call.boolean(2);
    let text = run(&mut held.decoder, held.fatal, bytes, last)?;
    Ok(call.string(&text))
}

/// `atob(text)`: `{ decoded }`, the bytes as a Latin-1 string, or `{ error }`.
fn atob(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let mut encoded = string(call, 0)?;
    // https://infra.spec.whatwg.org/#forgiving-base64, as Convex's `op_atob` forgives it.
    encoded.retain(|c| !c.is_ascii_whitespace());
    let config = base64_13::STANDARD_NO_PAD.decode_allow_trailing_bits(true);
    let out = call.object();
    if out.is_exception() {
        return Err(Fault::Pending);
    }
    match base64_13::decode_config(encoded, config) {
        Ok(bytes) => {
            let decoded: String = bytes.into_iter().map(char::from).collect();
            call.set(out, c"decoded", call.string(&decoded));
        }
        Err(error) => call.set(out, c"error", call.string(&error.to_string())),
    }
    Ok(out)
}

/// `btoa(text)`: `{ encoded }`, or `{ error }` for a character past Latin-1.
fn btoa(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let text = string(call, 0)?;
    let out = call.object();
    if out.is_exception() {
        return Err(Fault::Pending);
    }
    let bytes: Option<Vec<u8>> = text
        .chars()
        .map(|c| u8::try_from(u32::from(c)).ok())
        .collect();
    match bytes {
        Some(bytes) => call.set(out, c"encoded", call.string(&base64_13::encode(bytes))),
        None => call.set(
            out,
            c"error",
            call.string(
                "The string to be encoded contains characters outside of the Latin1 range.",
            ),
        ),
    }
    Ok(out)
}

fn fresh(label: &str, ignore_bom: bool) -> Option<Decoder> {
    let encoding = Encoding::for_label(label.as_bytes())?;
    Some(if ignore_bom {
        encoding.new_decoder_without_bom_handling()
    } else {
        encoding.new_decoder_with_bom_removal()
    })
}

/// `bytes` through `decoder`.
fn run(decoder: &mut Decoder, fatal: bool, bytes: &[u8], last: bool) -> Result<String, Fault> {
    let Some(length) = decoder.max_utf8_buffer_length(bytes.len()) else {
        return Err(Fault::kind(TOO_LARGE));
    };
    let mut output = vec![0u8; length];
    let written = if fatal {
        let (result, _, written) =
            decoder.decode_to_utf8_without_replacement(bytes, &mut output, last);
        if !matches!(result, DecoderResult::InputEmpty) {
            return Err(Fault::kind(MALFORMED));
        }
        written
    } else {
        let (result, _, written, _) = decoder.decode_to_utf8(bytes, &mut output, last);
        if !matches!(result, CoderResult::InputEmpty) {
            return Err(Fault::kind(MALFORMED));
        }
        written
    };
    output.truncate(written);
    String::from_utf8(output).map_err(|_| Fault::kind(MALFORMED))
}

/// The string argument at `at` as Convex's ops read one: UTF-8, each lone surrogate U+FFFD.
/// QuickJS writes a lone surrogate as its three-byte WTF-8 form, which this replaces.
fn string(call: &Call<'_>, at: usize) -> Result<String, Fault> {
    let value = call.arg(at);
    if !value.is_string() {
        return Err(Fault::kind("a native takes a string argument"));
    }
    let mut len = 0;
    // SAFETY: `value` is a live string of the context; the C string is freed below, once.
    let held = unsafe { sys::JS_ToCStringLen2(call.ctx, &raw mut len, value, false) };
    if held.is_null() {
        return Err(Fault::Pending);
    }
    // SAFETY: QuickJS lent `len` bytes at `held`, live until it is freed.
    let bytes = unsafe { std::slice::from_raw_parts(held.cast::<u8>(), len) };
    let mut out = String::with_capacity(len);
    let mut rest = bytes;
    loop {
        match std::str::from_utf8(rest) {
            Ok(valid) => {
                out.push_str(valid);
                break;
            }
            Err(error) => {
                let (valid, invalid) = rest.split_at(error.valid_up_to());
                out.push_str(std::str::from_utf8(valid).unwrap_or_default());
                out.push('\u{fffd}');
                let surrogate = matches!(invalid, [0xed, 0xa0..=0xbf, 0x80..=0xbf, ..]);
                let skip = if surrogate {
                    3
                } else {
                    error.error_len().unwrap_or(invalid.len())
                };
                rest = invalid.get(skip..).unwrap_or_default();
            }
        }
    }
    // SAFETY: `held` is the C string `JS_ToCStringLen2` lent, freed once.
    unsafe { sys::JS_FreeCString(call.ctx, held) };
    Ok(out)
}

#[cold]
#[inline(never)]
fn invalid(label: &str) -> Fault {
    Fault::Error(format!(
        "The encoding label provided ('{label}') is invalid."
    ))
}

/// The class of a streaming decoder's object, registered once for the engine.
fn class(call: &mut Call<'_>) -> Result<JSClassID, Fault> {
    let ctx = call.ctx;
    let state = &mut call.state().natives.text;
    if state.class != 0 {
        return Ok(state.class);
    }
    let definition = JSClassDef {
        class_name: c"TextDecoderResource".as_ptr(),
        finalizer: Some(finalize),
        gc_mark: ptr::null(),
        call: ptr::null(),
        exotic: ptr::null(),
    };
    let mut class = 0;
    // SAFETY: the context is live; QuickJS copies the definition's fields into its runtime.
    let registered = unsafe {
        let runtime = sys::JS_GetRuntime(ctx);
        sys::JS_NewClassID(runtime, &raw mut class);
        sys::JS_NewClass(runtime, class, &raw const definition)
    };
    if registered != 0 {
        return Err(unregistered());
    }
    state.class = class;
    Ok(class)
}

#[cold]
#[inline(never)]
fn unregistered() -> Fault {
    Fault::Error("the engine could not register the TextDecoder class".to_owned())
}

unsafe extern "C" fn finalize(_: *mut JSRuntime, value: JSValue) {
    let mut class = 0;
    // SAFETY: QuickJS finalizes an object of the class once, its opaque the `Stream` `decoder`
    // boxed, or null if it was never set.
    unsafe {
        let held = sys::JS_GetAnyOpaque(value, &raw mut class);
        if !held.is_null() {
            drop(Box::from_raw(held.cast::<Stream>()));
        }
    }
}
