//! docs/spec/runtime/engine.yaml, Urls

use std::ffi::CStr;
use std::future::Future;
use std::pin::pin;
use std::str::FromStr as _;
use std::task::{Context, Poll, Waker};

use url::{Url, form_urlencoded, quirks};

use crate::native::{Call, Entry, Fault, entry};
use crate::sys;
use crate::value::{Held, Spare, Stack};

pub(crate) const ENTRIES: &[Entry] = &[
    entry(c"parse", 2, parse),
    entry(c"update", 3, update),
    entry(c"pairs", 1, pairs),
    entry(c"serialize", 1, serialize),
    entry(c"mime", 1, mime),
    entry(c"multipart", 2, multipart),
];

/// docs/spec/runtime/engine.yaml, Urls
const MULTIPART_LIMIT: u64 = 20 << 20;

/// docs/spec/runtime/engine.yaml, Urls
fn parse<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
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

/// docs/spec/runtime/engine.yaml, Urls
fn update<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let original = call.text(0)?;
    let part = call.text(1)?;
    let mut url = Url::parse(original.str()).map_err(|error| Fault::Error(error.to_string()))?;
    if part.str() == "searchParams" {
        let pairs = pairs_of(&call.arg(2))?;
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
        "host" => quirks::set_host(&mut url, value).unwrap_or_default(),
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

/// docs/spec/runtime/engine.yaml, Urls
fn pairs<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let query = call.text(0)?;
    let ctx = call.ctx;
    let mut items = Stack::new(ctx, Spare::default());
    for (name, value) in form_urlencoded::parse(query.str().as_bytes()) {
        items.push(ctx.tuple([ctx.string(&name)?, ctx.string(&value)?])?);
    }
    Ok(items.array(0)?)
}

/// docs/spec/runtime/engine.yaml, Urls
fn serialize<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let pairs = pairs_of(&call.arg(0))?;
    let text = form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs)
        .finish();
    Ok(call.ctx.string(&text)?)
}

/// docs/spec/runtime/engine.yaml, Urls
fn mime<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let text = call.text(0)?;
    let ctx = call.ctx;
    let Ok(parsed) = mime::Mime::from_str(text.str()) else {
        return Ok(ctx.null());
    };
    let out = ctx.object()?;
    out.set(c"essence", ctx.string(parsed.essence_str())?);
    let boundary = match parsed.get_param(mime::BOUNDARY) {
        Some(boundary) => ctx.string(boundary.as_str())?,
        None => ctx.null(),
    };
    out.set(c"boundary", boundary);
    Ok(out)
}

/// docs/spec/runtime/engine.yaml, Urls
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

/// docs/spec/runtime/engine.yaml, Urls
fn multipart<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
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
    // docs/spec/runtime/engine.yaml, Urls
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
    let ctx = call.ctx;
    let mut items = Stack::new(ctx, Spare::default());
    for part in parts {
        let item = ctx.object()?;
        item.set(c"name", ctx.string(&part.name)?);
        let text = part
            .text
            .map_or_else(|| Ok(ctx.null()), |text| ctx.string(&text))?;
        item.set(c"text", text);
        let file = match part.file {
            None => ctx.null(),
            Some(file) => {
                let out = ctx.object()?;
                let content_type = file
                    .content_type
                    .map_or_else(|| Ok(ctx.null()), |content_type| ctx.string(&content_type))?;
                out.set(c"contentType", content_type);
                out.set(c"fileName", ctx.string(&file.file_name)?);
                out.set(c"data", ctx.buffer(&file.data)?);
                out
            }
        };
        item.set(c"file", file);
        items.push(item);
    }
    Ok(items.array(0)?)
}

/// docs/spec/runtime/engine.yaml, Urls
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

/// docs/spec/runtime/engine.yaml, Urls
fn parts<'c>(call: &Call<'c>, url: &Url) -> Result<Held<'c>, Fault> {
    let out = call.ctx.object()?;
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
        out.set(name, call.ctx.string(text)?);
    }
    Ok(out)
}

/// docs/spec/runtime/engine.yaml, Urls
fn pairs_of(array: &Held<'_>) -> Result<Vec<(String, String)>, Fault> {
    if !array.is_array() {
        return Err(not_array(array));
    }
    let count = u32::try_from(array.length()?).map_err(|_| Fault::range("too many pairs"))?;
    let mut out = Vec::with_capacity(usize::try_from(count).unwrap_or_default());
    for at in 0..count {
        let pair = array.index(at)?;
        let item = |index: u32| {
            let text = if let Ok(value) = pair.index(index) {
                (!value.is_undefined()).then(|| value.text()).flatten()
            } else {
                pair.ctx().swallow();
                None
            };
            text.map_or_else(String::new, |text| text.str().to_owned())
        };
        out.push((item(0), item(1)));
    }
    Ok(out)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn invalid(url: &str) -> Fault {
    Fault::Type(format!("Invalid URL: '{url}'"))
}

/// docs/spec/runtime/engine.yaml, Urls
#[cold]
#[optimize(size)]
#[inline(never)]
fn not_array(value: &Held<'_>) -> Fault {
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
