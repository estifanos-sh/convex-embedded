//! Language tags and available locales.

use icu::locale::Service;

use super::{fault, text};
use crate::native::{Call, Fault};
use crate::sys::JSValue;

const SERVICES: [Service; 6] = [
    Service::Collator,
    Service::Number,
    Service::Date,
    Service::Plural,
    Service::List,
    Service::Segmenter,
];

/// `canonical(tag)`: the canonical form of a structurally valid tag, or `""` where V8 throws.
pub(super) fn canonical(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let tag = text(call, 0)?;
    let canonical = call
        .state()
        .natives
        .intl
        .locale
        .canonical(&tag)
        .map_err(fault)?;
    Ok(call.string(canonical.as_deref().unwrap_or_default()))
}

/// `available(services, tag)`: the longest prefix of `tag` every service of the mask resolves
/// to, or `""`.
pub(super) fn available(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let mask = call.number(0)?;
    let tag = text(call, 1)?;
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the shim's mask of services, six bits"
    )]
    let mask = mask as i32;
    let services: Vec<Service> = SERVICES
        .into_iter()
        .filter(|service| mask & *service as i32 != 0)
        .collect();
    let found = call
        .state()
        .natives
        .intl
        .locale
        .available(&services, &tag)
        .map_err(fault)?;
    Ok(call.string(found.as_deref().unwrap_or_default()))
}

/// `valid(key, value)`: whether ICU accepts `value` for the Unicode extension `key`.
pub(super) fn valid(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let key = text(call, 0)?;
    let value = text(call, 1)?;
    let locales = &call.state().natives.intl.locale;
    let valid = match key.as_str() {
        "nu" => locales.numbering_valid(&value).map_err(fault)?,
        _ => false,
    };
    Ok(Call::boolean_value(valid))
}
