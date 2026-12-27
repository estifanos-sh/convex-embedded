//! docs/spec/runtime/engine.yaml, Texts, Held

use std::cell::RefCell;

use encoding_rs::{CoderResult, Decoder, DecoderResult, Encoding};

use crate::native::{Call, Entry, Fault, entry};
use crate::value::{Class, Held};

/// docs/spec/runtime/engine.yaml, Texts
const MALFORMED: &str = "The encoded data is not valid";
const TOO_LARGE: &str = "Value too large to decode";

pub(crate) const ENTRIES: &[Entry] = &[
    entry(c"encode", 1, encode),
    entry(c"into", 2, into),
    entry(c"size", 1, size),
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
    class: Class<Stream>,
}

/// docs/spec/runtime/engine.yaml, Held
struct Stream {
    decoder: RefCell<Decoder>,
    fatal: bool,
}

/// docs/spec/runtime/engine.yaml, Texts
fn encode<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let text = string(call, 0)?;
    Ok(call.ctx.uint8(text.as_bytes())?)
}

/// docs/spec/runtime/engine.yaml, Texts
fn into<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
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
    let out = call.ctx.object()?;
    out.set(c"bytes", call.ctx.uint8(bytes)?);
    #[expect(
        clippy::cast_precision_loss,
        reason = "counts of a string's units, far below 2^53"
    )]
    let (read, written) = (read as f64, written as f64);
    out.set(c"read", call.ctx.number(read));
    out.set(c"written", call.ctx.number(written));
    Ok(out)
}

/// docs/spec/runtime/shim.yaml, Spelled
fn size<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let text = call.text(0)?;
    #[expect(
        clippy::cast_precision_loss,
        reason = "a count of a string's bytes, far below 2^53"
    )]
    let bytes = text.str().len() as f64;
    Ok(call.ctx.number(bytes))
}

/// docs/spec/runtime/engine.yaml, Texts
fn label<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let text = string(call, 0)?;
    Ok(match Encoding::for_label_no_replacement(text.as_bytes()) {
        Some(encoding) => call.ctx.string(&encoding.name().to_lowercase())?,
        None => call.ctx.null(),
    })
}

/// docs/spec/runtime/engine.yaml, Texts
fn decode<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let bytes = call.bytes(0)?;
    let label = string(call, 1)?;
    let Some(mut decoder) = fresh(&label, call.boolean(3)) else {
        return Err(invalid(&label));
    };
    let text = run(&mut decoder, call.boolean(2), bytes, true)?;
    Ok(call.ctx.string(&text)?)
}

/// docs/spec/runtime/engine.yaml, Texts, Held
fn decoder<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let label = string(call, 0)?;
    let Some(decoder) = fresh(&label, call.boolean(2)) else {
        return Err(invalid(&label));
    };
    let fatal = call.boolean(1);
    let ctx = call.ctx;
    let decoder = RefCell::new(decoder);
    call.state()
        .natives
        .text
        .class
        .wrap(ctx, c"TextDecoderResource", Stream { decoder, fatal })
}

/// docs/spec/runtime/engine.yaml, Texts
fn stream<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let bytes = call.bytes(0)?;
    let object = call.arg(1);
    let Some(held) = call.state().natives.text.class.held(&object) else {
        return Err(Fault::kind("not a TextDecoder resource"));
    };
    let last = !call.boolean(2);
    let text = run(&mut held.decoder.borrow_mut(), held.fatal, bytes, last)?;
    Ok(call.ctx.string(&text)?)
}

/// docs/spec/runtime/engine.yaml, Texts
fn atob<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let mut encoded = string(call, 0)?;
    // docs/spec/runtime/engine.yaml, Texts
    encoded.retain(|c| !c.is_ascii_whitespace());
    let config = base64_13::STANDARD_NO_PAD.decode_allow_trailing_bits(true);
    let out = call.ctx.object()?;
    match base64_13::decode_config(encoded, config) {
        Ok(bytes) => {
            let decoded: String = bytes.into_iter().map(char::from).collect();
            out.set(c"decoded", call.ctx.string(&decoded)?);
        }
        Err(error) => out.set(c"error", call.ctx.string(&error.to_string())?),
    }
    Ok(out)
}

/// docs/spec/runtime/engine.yaml, Texts
fn btoa<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let text = string(call, 0)?;
    let out = call.ctx.object()?;
    let bytes: Option<Vec<u8>> = text
        .chars()
        .map(|c| u8::try_from(u32::from(c)).ok())
        .collect();
    match bytes {
        Some(bytes) => out.set(c"encoded", call.ctx.string(&base64_13::encode(bytes))?),
        None => out.set(
            c"error",
            call.ctx.string(
                "The string to be encoded contains characters outside of the Latin1 range.",
            )?,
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
    let text = value.try_text()?;
    let mut rest = text.bytes();
    let mut out = String::with_capacity(rest.len());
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
