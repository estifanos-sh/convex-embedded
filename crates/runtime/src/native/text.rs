//! docs/spec/runtime/engine.yaml, Texts, Held

use std::ffi::c_void;
use std::ptr;

use encoding_rs::{CoderResult, Decoder, DecoderResult, Encoding};

use crate::native::{Call, Entry, Fault, entry};
use crate::sys::{self, JSClassDef, JSClassID, JSRuntime, JSValue};

/// docs/spec/runtime/engine.yaml, Texts
const MALFORMED: &str = "The encoded data is not valid";
const TOO_LARGE: &str = "Value too large to decode";

pub(crate) const ENTRIES: &[Entry] = &[
    entry(c"encode", 1, encode),
    entry(c"into", 2, into),
    entry(c"label", 1, label),
    entry(c"decode", 4, decode),
    entry(c"decoder", 3, decoder),
    entry(c"stream", 3, stream),
    entry(c"atob", 1, atob),
    entry(c"btoa", 1, btoa),
];

/// docs/spec/runtime/engine.yaml, Held
#[derive(Default)]
pub(crate) struct State {
    class: JSClassID,
}

/// docs/spec/runtime/engine.yaml, Held
struct Stream {
    decoder: Decoder,
    fatal: bool,
}

/// docs/spec/runtime/engine.yaml, Texts
fn encode(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let text = string(call, 0)?;
    Ok(call.uint8(text.as_bytes()))
}

/// docs/spec/runtime/engine.yaml, Texts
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
        return Err(Fault::Thrown);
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

/// docs/spec/runtime/engine.yaml, Texts
fn label(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let text = string(call, 0)?;
    Ok(match Encoding::for_label_no_replacement(text.as_bytes()) {
        Some(encoding) => call.string(&encoding.name().to_lowercase()),
        None => JSValue::NULL,
    })
}

/// docs/spec/runtime/engine.yaml, Texts
fn decode(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let bytes = call.bytes(0)?;
    let label = string(call, 1)?;
    let Some(mut decoder) = fresh(&label, call.boolean(3)) else {
        return Err(invalid(&label));
    };
    let text = run(&mut decoder, call.boolean(2), bytes, true)?;
    Ok(call.string(&text))
}

/// docs/spec/runtime/engine.yaml, Texts, Held
fn decoder(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let label = string(call, 0)?;
    let Some(decoder) = fresh(&label, call.boolean(2)) else {
        return Err(invalid(&label));
    };
    let fatal = call.boolean(1);
    let class = class(call)?;
    // SAFETY: docs/spec/runtime/engine.yaml, Held
    let object = unsafe { sys::JS_NewObjectClass(call.ctx, class) };
    if object.is_exception() {
        return Err(Fault::Thrown);
    }
    let held = Box::into_raw(Box::new(Stream { decoder, fatal }));
    // SAFETY: docs/spec/runtime/engine.yaml, Held
    unsafe { sys::JS_SetOpaque(object, held.cast::<c_void>()) };
    Ok(object)
}

/// docs/spec/runtime/engine.yaml, Texts
fn stream(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let bytes = call.bytes(0)?;
    let class = class(call)?;
    // SAFETY: docs/spec/runtime/engine.yaml, Held
    let held = unsafe { sys::JS_GetOpaque(call.arg(1), class) };
    if held.is_null() {
        return Err(Fault::kind("not a TextDecoder resource"));
    }
    // SAFETY: docs/spec/runtime/engine.yaml, Held
    let held = unsafe { &mut *held.cast::<Stream>() };
    let last = !call.boolean(2);
    let text = run(&mut held.decoder, held.fatal, bytes, last)?;
    Ok(call.string(&text))
}

/// docs/spec/runtime/engine.yaml, Texts
fn atob(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let mut encoded = string(call, 0)?;
    // docs/spec/runtime/engine.yaml, Texts
    encoded.retain(|c| !c.is_ascii_whitespace());
    let config = base64_13::STANDARD_NO_PAD.decode_allow_trailing_bits(true);
    let out = call.object();
    if out.is_exception() {
        return Err(Fault::Thrown);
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

/// docs/spec/runtime/engine.yaml, Texts
fn btoa(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let text = string(call, 0)?;
    let out = call.object();
    if out.is_exception() {
        return Err(Fault::Thrown);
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

/// docs/spec/runtime/engine.yaml, Texts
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

/// docs/spec/runtime/engine.yaml, Texts, Natives
fn string(call: &Call<'_>, at: usize) -> Result<String, Fault> {
    let value = call.arg(at);
    if !value.is_string() {
        return Err(Fault::kind("a native takes a string argument"));
    }
    let mut len = 0;
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    let held = unsafe { sys::JS_ToCStringLen2(call.ctx, &raw mut len, value, false) };
    if held.is_null() {
        return Err(Fault::Thrown);
    }
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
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
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    unsafe { sys::JS_FreeCString(call.ctx, held) };
    Ok(out)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn invalid(label: &str) -> Fault {
    Fault::Error(format!(
        "The encoding label provided ('{label}') is invalid."
    ))
}

/// docs/spec/runtime/engine.yaml, Held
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
    // SAFETY: docs/spec/runtime/engine.yaml, Held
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
#[optimize(size)]
#[inline(never)]
fn unregistered() -> Fault {
    Fault::Error("the engine could not register the TextDecoder class".to_owned())
}

unsafe extern "C" fn finalize(_: *mut JSRuntime, value: JSValue) {
    let mut class = 0;
    // SAFETY: docs/spec/runtime/engine.yaml, Held
    unsafe {
        let held = sys::JS_GetAnyOpaque(value, &raw mut class);
        if !held.is_null() {
            drop(Box::from_raw(held.cast::<Stream>()));
        }
    }
}
