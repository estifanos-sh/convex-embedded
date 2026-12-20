//! docs/spec/runtime/engine.yaml, Held; docs/spec/runtime/globals.yaml, Temporal

use temporal_rs::{
    Duration, Instant, PlainDate, PlainDateTime, PlainMonthDay, PlainTime, PlainYearMonth,
    ZonedDateTime,
};

use crate::native::{Call, Fault};
use crate::sys::JSValue;

/// docs/spec/runtime/engine.yaml, Held
pub(crate) enum Held {
    Instant(Instant),
    Zoned(ZonedDateTime),
    Date(PlainDate),
    Time(PlainTime),
    DateTime(PlainDateTime),
    YearMonth(PlainYearMonth),
    MonthDay(PlainMonthDay),
    Duration(Duration),
}

/// docs/spec/runtime/engine.yaml, Held
pub(crate) fn wrap(call: &mut Call<'_>, value: Held) -> Result<JSValue, Fault> {
    let ctx = call.ctx;
    call.state()
        .natives
        .temporal
        .class
        .wrap(ctx, c"TemporalValue", value)
}

/// docs/spec/runtime/engine.yaml, Held
pub(crate) fn held<'a>(call: &mut Call<'a>, at: usize) -> Result<&'a Held, Fault> {
    let object = call.arg(at);
    let Some(held) = call.state().natives.temporal.class.held(object) else {
        return Err(Fault::kind("not a Temporal value"));
    };
    // SAFETY: docs/spec/runtime/engine.yaml, Held
    Ok(unsafe { held.as_ref() })
}
