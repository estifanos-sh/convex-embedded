import { Instant } from "./instant";
import { PlainDate } from "./plain-date";
import { PlainDateTime } from "./plain-date-time";
import { PlainMonthDay } from "./plain-month-day";
import { PlainTime } from "./plain-time";
import { PlainYearMonth } from "./plain-year-month";
import { ZonedDateTime } from "./zoned-date-time";
import type { Laid } from "../../../../../../docs/spec/runtime/shim.yaml";

/** {@link Laid} */
export type TemporalKind =
  | "Instant"
  | "ZonedDateTime"
  | "PlainDate"
  | "PlainTime"
  | "PlainDateTime"
  | "PlainYearMonth"
  | "PlainMonthDay";

/** {@link Laid} */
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

/** {@link Laid} */
export class TemporalFields {
  /** {@link Laid} */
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
