import { Instance } from "./made";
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
    const made = Instance.decode(value);
    if (made === undefined) return undefined;
    const { name } = made;
    return name === "Duration" ? undefined : made.core.slots(name, made.value);
  }
}
