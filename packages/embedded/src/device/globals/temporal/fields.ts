import { Instant } from "./instant";
import { PlainDate } from "./plain-date";
import { PlainDateTime } from "./plain-date-time";
import { PlainMonthDay } from "./plain-month-day";
import { PlainTime } from "./plain-time";
import { PlainYearMonth } from "./plain-year-month";
import { ZonedDateTime } from "./zoned-date-time";

/** The Temporal classes `Intl.DateTimeFormat` formats. */
export type TemporalKind =
  | "Instant"
  | "ZonedDateTime"
  | "PlainDate"
  | "PlainTime"
  | "PlainDateTime"
  | "PlainYearMonth"
  | "PlainMonthDay";

/**
 * A Temporal value's ISO fields: its date (1970-01-01 for an instant or a time) and time (midnight
 * for a date), its calendar (`iso8601` for an instant or a time), and for an instant or a zoned
 * value its epoch milliseconds, for a zoned value its time zone.
 */
export interface TemporalSlots {
  kind: TemporalKind;
  isoYear: number;
  isoMonth: number;
  isoDay: number;
  hour: number;
  minute: number;
  second: number;
  millisecond: number;
  microsecond: number;
  nanosecond: number;
  calendar: string;
  epochMilliseconds?: number;
  timeZone?: string;
}

/** Decodes a Temporal value for `Intl.DateTimeFormat` (V8's `HandleDateTimeTemporal*`). */
export class TemporalFields {
  /** `value`'s fields when it is a Temporal value `Intl.DateTimeFormat` formats. */
  static decode(value: unknown): TemporalSlots | undefined {
    return (
      Instant.brand.slots(value) ??
      ZonedDateTime.brand.slots(value) ??
      PlainDate.brand.slots(value) ??
      PlainTime.brand.slots(value) ??
      PlainDateTime.brand.slots(value) ??
      PlainYearMonth.brand.slots(value) ??
      PlainMonthDay.brand.slots(value)
    );
  }
}
