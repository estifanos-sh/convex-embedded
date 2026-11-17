//! `URL`, `URLSearchParams` and content types for the shim, parsed as Convex's runtime parses them
//! (its ops `url/getUrlInfo`, `url/updateUrlInfo`, `url/getUrlSearchParamPairs`,
//! `url/stringifyUrlSearchParams` and `headers/getMimeType`), by the same `url` and `mime` crates:
//! a URL's parts are the URL Standard's getters and setters, `url::quirks`.

use std::ffi::CStr;
use std::future::Future;
use std::pin::pin;
use std::str::FromStr as _;
use std::task::{Context, Poll, Waker};

use url::{Url, form_urlencoded, quirks};

use crate::native::{Call, Entry, Fault, Text, entry};
use crate::sys::{self, JSValue};

pub(crate) const ENTRIES: &[Entry] = &[
    entry(c"parse", 2, parse),
    entry(c"update", 3, update),
    entry(c"pairs", 1, pairs),
    entry(c"serialize", 1, serialize),
    entry(c"mime", 1, mime),
    entry(c"multipart", 2, multipart),
];

/// The most bytes a multipart body may hold, Convex's `MULTIPART_BODY_LIMIT`.
const MULTIPART_LIMIT: u64 = 20 << 20;

/// `parse(url, base)`: the parts of `url` against `base` (`null` for none).
fn parse(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let url = call.text(0)?;
    let base = if call.arg(1).is_string() {
        let text = call.text(1)?;
        match Url::parse(text.str()) {
            Ok(base) => Some(base),
            Err(_) => return Err(invalid(text.str())),
        }
    } else {
        None
    };
    match Url::options().base_url(base.as_ref()).parse(url.str()) {
        Ok(parsed) => parts(call, &parsed),
        Err(_) => Err(invalid(url.str())),
    }
}

/// `update(href, part, value)`: `href` with `part` set to `value` by the URL Standard's setters
/// (`url::quirks`), which leave the URL as it was for a value they refuse.
fn update(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let original = call.text(0)?;
    let part = call.text(1)?;
    let mut url = Url::parse(original.str()).map_err(|error| Fault::Error(error.to_string()))?;
    if part.str() == "searchParams" {
        let pairs = pairs_of(call, call.arg(2))?;
        if pairs.is_empty() {
            url.set_query(None);
        } else {
            url.query_pairs_mut().clear().extend_pairs(pairs).finish();
        }
        return parts(call, &url);
    }
    let value = call.text(2)?;
    let value = value.str();
    match part.str() {
        "hash" => quirks::set_hash(&mut url, value),
        "hostname" => quirks::set_hostname(&mut url, value).unwrap_or_default(),
        "href" => quirks::set_href(&mut url, value).map_err(|_| invalid(value))?,
        "password" => quirks::set_password(&mut url, value).unwrap_or_default(),
        "pathname" => quirks::set_pathname(&mut url, value),
        "port" => quirks::set_port(&mut url, value).unwrap_or_default(),
        "protocol" => quirks::set_protocol(&mut url, value).unwrap_or_default(),
        "search" => quirks::set_search(&mut url, value),
        "username" => quirks::set_username(&mut url, value).unwrap_or_default(),
        _ => return Err(Fault::kind("no such URL part")),
    }
    parts(call, &url)
}

/// `pairs(query)`: the name and value pairs of an `application/x-www-form-urlencoded` string.
fn pairs(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let query = call.text(0)?;
    let items: Vec<JSValue> = form_urlencoded::parse(query.str().as_bytes())
        .map(|(name, value)| call.array(&[call.string(&name), call.string(&value)]))
        .collect();
    Ok(call.array(&items))
}

/// `serialize(pairs)`: `pairs` as an `application/x-www-form-urlencoded` string.
fn serialize(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let pairs = pairs_of(call, call.arg(0))?;
    let text = form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs)
        .finish();
    Ok(call.string(&text))
}

/// `mime(contentType)`: `{ essence, boundary }`, or `null` for a content type that does not parse.
fn mime(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let text = call.text(0)?;
    let Ok(parsed) = mime::Mime::from_str(text.str()) else {
        return Ok(JSValue::NULL);
    };
    let out = call.object();
    if out.is_exception() {
        return Err(Fault::Pending);
    }
    call.set(out, c"essence", call.string(parsed.essence_str()));
    let boundary = match parsed.get_param(mime::BOUNDARY) {
        Some(boundary) => call.string(boundary.as_str()),
        None => JSValue::NULL,
    };
    call.set(out, c"boundary", boundary);
    Ok(out)
}

/// One entry of a multipart form: its name, and its text or its file.
struct FormPart {
    name: String,
    text: Option<String>,
    file: Option<FormFile>,
}

struct FormFile {
    content_type: Option<String>,
    file_name: String,
    data: multer::bytes::Bytes,
}

/// `multipart(contentType, bytes)`: the entries of a `multipart/form-data` body, parsed by
/// `multer` as Convex's `form/parseMultiPart` parses one (`isolate/src/environment/action/
/// stream.rs`, `run_parse_multi_part`), with its errors' texts.
fn multipart(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let content_type = call.text(0)?;
    let content_type = content_type.str();
    let body = multer::bytes::Bytes::copy_from_slice(call.bytes(1)?);
    let boundary = multer::parse_boundary(content_type).map_err(|_| {
        Fault::Error(format!(
            "multi-part form invalid boundary: '{content_type}'"
        ))
    })?;
    let stream = futures_util::stream::once(async move { Ok::<_, std::convert::Infallible>(body) });
    let constraints = multer::Constraints::new()
        .size_limit(multer::SizeLimit::new().whole_stream(MULTIPART_LIMIT));
    let mut form = multer::Multipart::with_constraints(stream, boundary, constraints);
    // The body is all in memory, so every future here is ready when polled: no runtime is needed.
    let mut parts = pin!(async {
        let mut parts = Vec::new();
        while let Some(field) = form
            .next_field()
            .await
            .map_err(|error| multipart_fault(&error))?
        {
            let Some(name) = field.name().map(str::to_owned) else {
                return Err(Fault::Error(
                    "multi-part form entry missing 'name'".to_owned(),
                ));
            };
            let part = match field.file_name().map(str::to_owned) {
                None => FormPart {
                    name,
                    text: Some(
                        field
                            .text()
                            .await
                            .map_err(|error| multipart_fault(&error))?,
                    ),
                    file: None,
                },
                Some(file_name) => {
                    let content_type = field.content_type().map(ToString::to_string);
                    let data = field
                        .bytes()
                        .await
                        .map_err(|error| multipart_fault(&error))?;
                    FormPart {
                        name,
                        text: None,
                        file: Some(FormFile {
                            content_type,
                            file_name,
                            data,
                        }),
                    }
                }
            };
            parts.push(part);
        }
        Ok(parts)
    });
    let Poll::Ready(parts) = parts.as_mut().poll(&mut Context::from_waker(Waker::noop())) else {
        return Err(Fault::Error(
            "a multi-part body was not all in memory".to_owned(),
        ));
    };
    let parts = parts?;
    let mut items = Vec::with_capacity(parts.len());
    for part in parts {
        let item = call.object();
        if item.is_exception() {
            return Err(Fault::Pending);
        }
        call.set(item, c"name", call.string(&part.name));
        let text = part.text.map_or(JSValue::NULL, |text| call.string(&text));
        call.set(item, c"text", text);
        let file = match part.file {
            None => JSValue::NULL,
            Some(file) => {
                let out = call.object();
                if out.is_exception() {
                    return Err(Fault::Pending);
                }
                let content_type = file
                    .content_type
                    .map_or(JSValue::NULL, |content_type| call.string(&content_type));
                call.set(out, c"contentType", content_type);
                call.set(out, c"fileName", call.string(&file.file_name));
                call.set(out, c"data", call.buffer(&file.data));
                out
            }
        };
        call.set(item, c"file", file);
        items.push(item);
    }
    Ok(call.array(&items))
}

/// A `multer` error as Convex's `map_multer_error` reports it: a malformed form names itself.
#[cold]
#[optimize(size)]
#[inline(never)]
fn multipart_fault(error: &multer::Error) -> Fault {
    match error {
        multer::Error::StreamSizeExceeded { .. }
        | multer::Error::FieldSizeExceeded { .. }
        | multer::Error::IncompleteFieldData { .. }
        | multer::Error::IncompleteHeaders
        | multer::Error::ReadHeaderFailed(_)
        | multer::Error::DecodeHeaderName { .. }
        | multer::Error::DecodeHeaderValue { .. }
        | multer::Error::IncompleteStream
        | multer::Error::NoMultipart
        | multer::Error::DecodeContentType(_)
        | multer::Error::NoBoundary => Fault::Error(format!("invalid multi-part form: '{error}'")),
        _ => Fault::Error(error.to_string()),
    }
}

/// The parts of `url` as the URL Standard's getters answer them (`url::quirks`).
fn parts(call: &Call<'_>, url: &Url) -> Result<JSValue, Fault> {
    let out = call.object();
    if out.is_exception() {
        return Err(Fault::Pending);
    }
    let origin = quirks::origin(url);
    let fields: [(&CStr, &str); 11] = [
        (c"href", quirks::href(url)),
        (c"origin", &origin),
        (c"protocol", quirks::protocol(url)),
        (c"username", quirks::username(url)),
        (c"password", quirks::password(url)),
        (c"host", quirks::host(url)),
        (c"hostname", quirks::hostname(url)),
        (c"port", quirks::port(url)),
        (c"pathname", quirks::pathname(url)),
        (c"search", quirks::search(url)),
        (c"hash", quirks::hash(url)),
    ];
    for (name, text) in fields {
        call.set(out, name, call.string(text));
    }
    Ok(out)
}

/// The pairs an array of `[name, value]` arrays holds, each element as its string.
fn pairs_of(call: &Call<'_>, array: JSValue) -> Result<Vec<(String, String)>, Fault> {
    let ctx = call.ctx;
    // SAFETY: `array` is a live value of the context.
    if !unsafe { sys::JS_IsArray(array) } {
        return Err(not_array(array));
    }
    let mut len = 0i64;
    // SAFETY: `array` is a live value of the context.
    if unsafe { sys::JS_GetLength(ctx, array, &raw mut len) } < 0 {
        return Err(Fault::Pending);
    }
    let count = u32::try_from(len).map_err(|_| Fault::range("too many pairs"))?;
    let mut out = Vec::with_capacity(usize::try_from(count).unwrap_or_default());
    for at in 0..count {
        // SAFETY: `array` is live; the element answered is owned here and freed below.
        let pair = unsafe { sys::JS_GetPropertyUint32(ctx, array, at) };
        if pair.is_exception() {
            return Err(Fault::Pending);
        }
        let item = |index: u32| {
            // SAFETY: `pair` is live until it is freed below; the element is owned here.
            let value = unsafe { sys::JS_GetPropertyUint32(ctx, pair, index) };
            let text = Text::of(ctx, value).str().to_owned();
            // SAFETY: `value` is owned here and freed once.
            unsafe { sys::JS_FreeValue(ctx, value) };
            text
        };
        let name = item(0);
        let value = item(1);
        // SAFETY: `pair` is owned here and freed once.
        unsafe { sys::JS_FreeValue(ctx, pair) };
        out.push((name, value));
    }
    Ok(out)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn invalid(url: &str) -> Fault {
    Fault::Type(format!("Invalid URL: '{url}'"))
}

/// The error Convex's op argument decoder (`serde_v8`) answers for pairs that are not an array.
#[cold]
#[optimize(size)]
#[inline(never)]
fn not_array(value: JSValue) -> Fault {
    let kind = match value.tag() {
        sys::JS_TAG_UNDEFINED => "undefined",
        sys::JS_TAG_NULL => "null",
        sys::JS_TAG_BOOL => "boolean",
        sys::JS_TAG_INT | sys::JS_TAG_FLOAT64 => "number",
        sys::JS_TAG_STRING | sys::JS_TAG_STRING_ROPE => "string",
        sys::JS_TAG_BIG_INT => "bigint",
        _ => "object",
    };
    Fault::Error(format!(
        "serde_v8 error: invalid type; expected: array, got: {kind}"
    ))
}
