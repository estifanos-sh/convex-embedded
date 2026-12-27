import type { Laid } from "../../../../../../docs/spec/runtime/shim.yaml";

type Argument = string | number | boolean | undefined;

/** {@link Laid} */
export interface TemporalNatives {
  /** {@link Laid} */
  temporalMake(kind: number, ...record: Argument[]): object;
  /** {@link Laid} */
  temporalParse(
    kind: number,
    text: string,
    disambiguation?: Argument,
    offsetOption?: Argument,
  ): object | string | undefined;
  /** {@link Laid} */
  temporalGet(value: object, field: number): string | number | boolean | undefined;
  /** {@link Laid} */
  temporalCall(
    op: number,
    value: object,
    other: object | undefined,
    relativeTo: object | undefined,
    ...record: Argument[]
  ): object | string | number | boolean | null;
  /** {@link Laid} */
  temporalIso(value: object): number[];
}

/** {@link Laid} */
export type TemporalRecord = Record<string, string | number | boolean>;

const MAKES = [
  "Instant",
  "Milliseconds",
  "ZonedDateTime",
  "PlainDate",
  "PlainTime",
  "PlainDateTime",
  "PlainYearMonth",
  "PlainMonthDay",
  "Duration",
  "PartialDuration",
  "DatePartial",
  "MonthDayPartial",
  "YearMonthPartial",
  "TimePartial",
  "DateTimePartial",
  "ZonedPartial",
  "RelativePartial",
] as const;

const PARSES = [
  "Instant",
  "Duration",
  "PlainTime",
  "PlainDate",
  "PlainDateTime",
  "PlainYearMonth",
  "PlainMonthDay",
  "ZonedDateTime",
  "RelativeTo",
  "TimeZone",
  "TimeZoneIdentifier",
  "Offset",
  "Calendar",
  "CalendarName",
] as const;

const CALLS = [
  "add",
  "subtract",
  "until",
  "since",
  "round",
  "compare",
  "equals",
  "with",
  "withCalendar",
  "withTimeZone",
  "withPlainTime",
  "toString",
  "toInstant",
  "toPlainDate",
  "toPlainTime",
  "toPlainDateTime",
  "toPlainYearMonth",
  "toPlainMonthDay",
  "toZonedDateTime",
  "toZonedDateTimeISO",
  "startOfDay",
  "transition",
  "negated",
  "abs",
  "total",
] as const;

const GETS = [
  "calendarId",
  "era",
  "eraYear",
  "year",
  "month",
  "monthCode",
  "daysInMonth",
  "daysInYear",
  "monthsInYear",
  "inLeapYear",
  "day",
  "dayOfWeek",
  "dayOfYear",
  "weekOfYear",
  "yearOfWeek",
  "daysInWeek",
  "hour",
  "minute",
  "second",
  "millisecond",
  "microsecond",
  "nanosecond",
  "epochMilliseconds",
  "epochNanoseconds",
  "timeZoneId",
  "hoursInDay",
  "offsetNanoseconds",
  "offset",
  "years",
  "months",
  "weeks",
  "days",
  "hours",
  "minutes",
  "seconds",
  "milliseconds",
  "microseconds",
  "nanoseconds",
  "sign",
  "blank",
] as const;

const RECORD = [
  "calendar",
  "timeZone",
  "year",
  "month",
  "monthCode",
  "day",
  "era",
  "eraYear",
  "hour",
  "minute",
  "second",
  "millisecond",
  "microsecond",
  "nanosecond",
  "offset",
  "overflow",
  "disambiguation",
  "offsetOption",
  "ns",
  "ms",
] as const;

/** {@link Laid} */
export const DURATION_FIELDS = [
  "years",
  "months",
  "weeks",
  "days",
  "hours",
  "minutes",
  "seconds",
  "milliseconds",
  "microseconds",
  "nanoseconds",
] as const;

const ROUNDING = [
  "largestUnit",
  "smallestUnit",
  "roundingMode",
  "roundingIncrement",
  "unit",
] as const;

const TEXT = [
  "calendarName",
  "fractionalSecondDigits",
  "smallestUnit",
  "roundingMode",
  "offset",
  "timeZoneName",
  "timeZone",
  "direction",
] as const;

/** {@link Laid} */
export type Make = (typeof MAKES)[number];
/** {@link Laid} */
export type Parse = (typeof PARSES)[number];
/** {@link Laid} */
export type Call = (typeof CALLS)[number];
/** {@link Laid} */
export type Get = (typeof GETS)[number];

/** {@link Laid} */
export class Records {
  constructor(private readonly natives: TemporalNatives) {}

  temporalMake(kind: Make, record: TemporalRecord): object {
    const args: [number, ...Argument[]] = [MAKES.indexOf(kind)];
    const layout = kind === "Duration" || kind === "PartialDuration" ? DURATION_FIELDS : RECORD;
    Records.#lay(args, layout, record);
    return Reflect.apply(this.natives.temporalMake, this.natives, args);
  }

  /** {@link Laid} */
  temporalParse(
    kind: Parse,
    text: string,
    disambiguation?: Argument,
    offsetOption?: Argument,
  ): object | string | undefined {
    const at = PARSES.indexOf(kind);
    return this.natives.temporalParse(at, text, disambiguation, offsetOption);
  }

  temporalGet(value: object, field: Get): string | number | boolean | undefined {
    return this.natives.temporalGet(value, GETS.indexOf(field));
  }

  temporalCall(
    op: Call,
    value: object,
    other?: object,
    relativeTo?: object,
    record: TemporalRecord = {},
  ): object | string | number | boolean | null {
    const args: [number, object, object | undefined, object | undefined, ...Argument[]] = [
      CALLS.indexOf(op),
      value,
      other,
      relativeTo,
    ];
    const layout =
      op === "until" || op === "since" || op === "round" || op === "total"
        ? ROUNDING
        : op === "toString" || op === "transition"
          ? TEXT
          : RECORD;
    Records.#lay(args, layout, record);
    return Reflect.apply(this.natives.temporalCall, this.natives, args);
  }

  temporalIso(value: object): number[] {
    return this.natives.temporalIso(value);
  }

  /** {@link Laid} */
  static #lay(
    args: { push(value: Argument): void },
    layout: readonly string[],
    record: TemporalRecord,
  ): void {
    for (let at = 0; at < layout.length; at++) {
      const name = layout[at] ?? "";
      args.push(Object.hasOwn(record, name) ? record[name] : undefined);
    }
  }
}
