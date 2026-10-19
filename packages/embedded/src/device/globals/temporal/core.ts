import { DateTimeFormat } from "../intl/datetime";
import { DurationFormat } from "../intl/duration";
import type { Icu } from "../intl/icu";
import { Options } from "../intl/options";
import { Duration } from "./duration";
import { Instant } from "./instant";
import type { TemporalKind, TemporalSlots } from "./fields";
import type { TemporalNatives, TemporalRecord } from "./natives";
import { PlainDate } from "./plain-date";
import { PlainDateTime } from "./plain-date-time";
import { PlainMonthDay } from "./plain-month-day";
import { PlainTime } from "./plain-time";
import { PlainYearMonth } from "./plain-year-month";
import { ZonedDateTime } from "./zoned-date-time";

/** What a Temporal class is constructed with when the shim makes it from a value it computed. */
export class Made {
  constructor(
    readonly core: Core,
    readonly value: object,
  ) {}
}

/** The groups of units an option may name (V8's `UnitGroup`). */
export type Group = "date" | "time" | "datetime";

/** Which fields `PrepareCalendarFields` reads. */
export interface Wanted {
  day?: boolean;
  month?: boolean;
  year?: boolean;
  time?: boolean;
  offset?: boolean;
  timeZone?: boolean;
}

const UNITS = new Map([
  ["year", "year"],
  ["month", "month"],
  ["week", "week"],
  ["day", "day"],
  ["hour", "hour"],
  ["minute", "minute"],
  ["second", "second"],
  ["millisecond", "millisecond"],
  ["microsecond", "microsecond"],
  ["nanosecond", "nanosecond"],
  ["auto", "auto"],
  ["years", "year"],
  ["months", "month"],
  ["weeks", "week"],
  ["days", "day"],
  ["hours", "hour"],
  ["minutes", "minute"],
  ["seconds", "second"],
  ["milliseconds", "millisecond"],
  ["microseconds", "microsecond"],
  ["nanoseconds", "nanosecond"],
]);

const DATE_UNITS = new Set(["year", "month", "week", "day"]);

const MODES = [
  "ceil",
  "floor",
  "expand",
  "trunc",
  "halfCeil",
  "halfFloor",
  "halfExpand",
  "halfTrunc",
  "halfEven",
] as const;

/**
 * The half of V8's `Temporal` that reads arguments (`src/objects/js-temporal-objects.cc`):
 * numbers converted as `ToIntegerWithTruncation` and its kin, property bags read in V8's field
 * order (`PrepareCalendarFields`), options read in each method's order, with V8's texts for what
 * it refuses; and the conversions (`ToTemporalDate` and the others) every class shares.
 */
export class Core {
  constructor(
    readonly natives: TemporalNatives,
    readonly icu: Icu,
  ) {}

  /** A value's ISO fields as `TemporalFields` answers them. */
  slots(kind: TemporalKind, value: object): TemporalSlots {
    const [
      isoYear = 1970,
      isoMonth = 1,
      isoDay = 1,
      hour = 0,
      minute = 0,
      second = 0,
      millisecond = 0,
      microsecond = 0,
      nanosecond = 0,
      epochMilliseconds,
    ] = this.natives.temporalIso(value);
    const calendar =
      kind === "Instant" || kind === "PlainTime" ? "iso8601" : this.calendarId(value);
    const slots: TemporalSlots = {
      kind,
      isoYear,
      isoMonth,
      isoDay,
      hour,
      minute,
      second,
      millisecond,
      microsecond,
      nanosecond,
      calendar,
    };
    if (epochMilliseconds !== undefined) slots.epochMilliseconds = epochMilliseconds;
    if (kind === "ZonedDateTime")
      slots.timeZone = Core.text(this.natives.temporalGet(value, "timeZoneId"));
    return slots;
  }

  /** A string the natives answered. */
  static text(value: unknown): string {
    return typeof value === "string" ? value : "";
  }

  /** ECMAScript's `ToString`. */
  static string(value: unknown): string {
    if (typeof value === "symbol") throw new TypeError("Cannot convert a Symbol value to a string");
    const text: unknown = Reflect.apply(String, undefined, [value]);
    return typeof text === "string" ? text : "";
  }

  /** A calendared value's calendar identifier. */
  calendarId(value: object): string {
    return Core.text(this.natives.temporalGet(value, "calendarId"));
  }

  static range(text: string): RangeError {
    return new RangeError(`Temporal error: ${text}`);
  }

  static type(text: string): TypeError {
    return new TypeError(`Temporal error: ${text}`);
  }

  /** `value` when it is an object (ECMAScript's `IsJSReceiver`). */
  static receiver(value: unknown): object | undefined {
    if ((typeof value === "object" && value !== null) || typeof value === "function") return value;
    return undefined;
  }

  /** ECMAScript's `ToNumber`, which refuses a BigInt or a Symbol. */
  static number(value: unknown): number {
    const primitive = Core.receiver(value) === undefined ? value : Core.primitive(value, "number");
    if (typeof primitive === "bigint")
      throw new TypeError("Cannot convert a BigInt value to a number");
    if (typeof primitive === "symbol")
      throw new TypeError("Cannot convert a Symbol value to a number");
    return Number(primitive);
  }

  /** V8's `ToIntegerIfIntegral`. */
  static integral(value: unknown): number {
    const number = Core.number(value);
    if (!Number.isFinite(number) || Math.trunc(number) !== number)
      throw Core.range("Expected finite integer.");
    return number;
  }

  /** V8's `ToIntegerWithTruncation`. */
  static truncation(value: unknown): number {
    const number = Core.number(value);
    if (!Number.isFinite(number)) throw Core.range("Expected finite integer.");
    return Math.trunc(number);
  }

  /** V8's `ToIntegerWithTruncationOrZero`. */
  static truncationOrZero(value: unknown): number {
    return value === undefined ? 0 : Core.truncation(value);
  }

  /** V8's `ToPositiveIntegerWithTruncation`. */
  static positive(value: unknown): number {
    const integer = Core.truncation(value);
    if (integer <= 0) throw Core.range("Expected positive integer.");
    return integer;
  }

  /** ECMAScript's `ToPrimitive`. */
  static primitive(value: unknown, hint: "string" | "number" = "string"): unknown {
    if (Core.receiver(value) === undefined) return value;
    const object = Core.receiver(value) ?? {};
    const exotic: unknown = Reflect.get(object, Symbol.toPrimitive);
    if (exotic !== undefined && exotic !== null) {
      if (typeof exotic !== "function") throw new TypeError("Symbol.toPrimitive is not a function");
      const out: unknown = Reflect.apply(exotic, object, [hint]);
      if (Core.receiver(out) !== undefined)
        throw new TypeError("Cannot convert object to primitive value");
      return out;
    }
    for (const name of hint === "string" ? ["toString", "valueOf"] : ["valueOf", "toString"]) {
      const method: unknown = Reflect.get(object, name);
      if (typeof method === "function") {
        const out: unknown = Reflect.apply(method, object, []);
        if (Core.receiver(out) === undefined) return out;
      }
    }
    throw new TypeError("Cannot convert object to primitive value");
  }

  /**
   * `toLocaleString`: `value` formatted as V8's `TemporalToLocaleString` formats it with a new
   * `Intl.DateTimeFormat`, or, for a duration, with a new `Intl.DurationFormat`.
   */
  localized(
    value: object,
    locales: unknown,
    options: unknown,
    kind: "DateTimeFormat" | "DurationFormat",
    method: string,
  ): unknown {
    if (kind === "DateTimeFormat")
      return DateTimeFormat.localized(this.icu, value, locales, options, method);
    return DurationFormat.localized(this.icu, value, locales, options, method);
  }

  /** V8's `ToMonthCode`. */
  static monthCode(value: unknown): string {
    const code = Core.primitive(value);
    if (typeof code !== "string") throw Core.type("Month code out of range.");
    if (!/^M[0-9]{2}L?$/.test(code) || code === "M00") throw Core.range("Month code out of range.");
    return code;
  }

  /** V8's `ToOffsetString`. */
  offset(value: unknown): string {
    const offset = Core.primitive(value);
    if (typeof offset !== "string") throw Core.type("Offset must be string.");
    this.natives.temporalParse("Offset", offset, null);
    return offset;
  }

  /** V8's `ToTemporalTimeZoneIdentifier`: the identifier of a time zone or of a zoned value's. */
  timeZone(value: unknown): string {
    const zoned = ZonedDateTime.brand.value(value);
    if (zoned !== undefined) return Core.text(this.natives.temporalGet(zoned, "timeZoneId"));
    if (typeof value !== "string")
      throw Core.type("Time zone must be string or ZonedDateTime object.");
    return Core.text(this.natives.temporalParse("TimeZone", value, null));
  }

  /** The calendar of a Temporal value that has one. */
  calendarOf(value: unknown): string | undefined {
    const held =
      PlainDate.brand.value(value) ??
      PlainDateTime.brand.value(value) ??
      PlainMonthDay.brand.value(value) ??
      PlainYearMonth.brand.value(value) ??
      ZonedDateTime.brand.value(value);
    return held === undefined ? undefined : this.calendarId(held);
  }

  /** V8's `ToTemporalCalendarIdentifier`. */
  calendar(value: unknown): string {
    const own = this.calendarOf(value);
    if (own !== undefined) return own;
    if (typeof value !== "string")
      throw Core.type("Calendar must be string or calendared Temporal object.");
    const id = Core.text(this.natives.temporalParse("Calendar", value, null));
    if (id === "") throw Core.range("Invalid calendar string");
    return id;
  }

  /** V8's `GetTemporalCalendarIdentifierWithISODefault`. */
  calendarOrIso(item: object): string {
    const own = this.calendarOf(item);
    if (own !== undefined) return own;
    const calendar: unknown = Reflect.get(item, "calendar");
    return calendar === undefined ? "iso8601" : this.calendar(calendar);
  }

  /** V8's `CanonicalizeCalendar`, for a constructor's calendar argument. */
  canonical(value: unknown): string {
    if (value === undefined) return "iso8601";
    if (typeof value !== "string") throw Core.type("Calendar must be string.");
    const id = Core.text(this.natives.temporalParse("CalendarName", value, null));
    if (id === "") throw new RangeError(`Temporal error: Unknown calendar type ${value}.`);
    return id;
  }

  /** V8's `PrepareCalendarFields`: the fields `wanted` names, read in alphabetical order. */
  fields(
    calendar: string,
    item: object,
    wanted: Wanted,
    required: "none" | "partial" | "timeZone",
  ): TemporalRecord {
    const eras = calendar !== "iso8601" && calendar !== "chinese" && calendar !== "dangi";
    const out: TemporalRecord = { calendar };
    let any = false;
    const read = (
      name: string,
      on: boolean | undefined,
      convert: (value: unknown) => string | number,
    ): void => {
      if (on !== true) return;
      const value: unknown = Reflect.get(item, name);
      if (value === undefined) {
        if (name === "timeZone" && required === "timeZone")
          throw Core.type("Must specify time zone.");
        return;
      }
      any = true;
      out[name] = convert(value);
    };
    read("day", wanted.day, (value) => Core.positive(value));
    read("era", wanted.year === true && eras, (value) => Core.string(value));
    read("eraYear", wanted.year === true && eras, (value) => Core.truncation(value));
    read("hour", wanted.time, (value) => Core.truncation(value));
    read("microsecond", wanted.time, (value) => Core.truncation(value));
    read("millisecond", wanted.time, (value) => Core.truncation(value));
    read("minute", wanted.time, (value) => Core.truncation(value));
    read("month", wanted.month, (value) => Core.positive(value));
    read("monthCode", wanted.month, (value) => Core.monthCode(value));
    read("nanosecond", wanted.time, (value) => Core.truncation(value));
    read("offset", wanted.offset, (value) => this.offset(value));
    read("second", wanted.time, (value) => Core.truncation(value));
    read("timeZone", wanted.timeZone, (value) => this.timeZone(value));
    read("year", wanted.year, (value) => Core.truncation(value));
    if (required === "partial" && !any)
      throw Core.type("Must specify at least one calendar field.");
    return out;
  }

  /** V8's `ToTemporalTimeRecord`. */
  static time(item: object, partial: boolean): TemporalRecord {
    const out: TemporalRecord = partial
      ? {}
      : { hour: 0, minute: 0, second: 0, millisecond: 0, microsecond: 0, nanosecond: 0 };
    let any = false;
    for (const name of ["hour", "microsecond", "millisecond", "minute", "nanosecond", "second"]) {
      const value: unknown = Reflect.get(item, name);
      if (value === undefined) continue;
      out[name] = Core.truncation(value);
      any = true;
    }
    if (!any) throw Core.type("Must specify at least one time field.");
    return out;
  }

  /** V8's `IsPartialTemporalObject`: `value` when it is a property bag `with` takes. */
  static partial(value: unknown): object | undefined {
    const object = Core.receiver(value);
    if (object === undefined) return undefined;
    if (
      PlainDate.brand.value(object) !== undefined ||
      PlainDateTime.brand.value(object) !== undefined ||
      PlainMonthDay.brand.value(object) !== undefined ||
      PlainTime.brand.value(object) !== undefined ||
      PlainYearMonth.brand.value(object) !== undefined ||
      ZonedDateTime.brand.value(object) !== undefined
    ) {
      return undefined;
    }
    if (Reflect.get(object, "calendar") !== undefined) return undefined;
    return Reflect.get(object, "timeZone") === undefined ? object : undefined;
  }

  /** A string option of `values` in an options value that is not read when `undefined`. */
  private static choose(
    options: unknown,
    name: string,
    values: readonly string[],
    fallback: string,
    method: string,
  ): string {
    if (options === undefined) return fallback;
    const object = Core.receiver(options);
    if (object === undefined)
      throw new TypeError(`Temporal error: Option must be object: ${name}.`);
    return new Options(object, method).string(name, values, fallback);
  }

  /** V8's `ToTemporalOverflowHandleUndefined`. */
  static overflow(options: unknown, method: string): string {
    return Core.choose(options, "overflow", ["constrain", "reject"], "constrain", method);
  }

  static disambiguation(options: unknown, method: string): string {
    return Core.choose(
      options,
      "disambiguation",
      ["compatible", "earlier", "later", "reject"],
      "compatible",
      method,
    );
  }

  static offsetOption(options: unknown, fallback: string, method: string): string {
    return Core.choose(options, "offset", ["prefer", "use", "ignore", "reject"], fallback, method);
  }

  /** V8's `GetZDTOptions`: disambiguation, offset and overflow. */
  static zoned(options: unknown, method: string): TemporalRecord {
    return {
      disambiguation: Core.disambiguation(options, method),
      offsetOption: Core.offsetOption(options, "reject", method),
      overflow: Core.overflow(options, method),
    };
  }

  /** V8's `GetTemporalUnitValuedOption`, its plural names singular. */
  static unit(options: Options, name: string, required: boolean): string | undefined {
    const value = options.get(name);
    if (value === undefined && !required) return undefined;
    const text = value === undefined ? "undefined" : Core.string(value);
    const unit = UNITS.get(text);
    if (unit === undefined || value === undefined) {
      throw new RangeError(
        `Value ${text} out of range for ${options.method} options property ${name}`,
      );
    }
    return unit;
  }

  /** V8's `ValidateTemporalUnitValue`. */
  static validate(unit: string | undefined, group: Group, extra?: string): void {
    if (unit === undefined || unit === extra) return;
    if (unit === "auto") throw Core.range("Auto unit not allowed here");
    const date = DATE_UNITS.has(unit);
    if (date ? group === "time" : group === "date")
      throw Core.range("Found date unit, expect time unit");
  }

  /** V8's `GetRoundingIncrementOption`. */
  static increment(options: Options): number {
    const value = options.get("roundingIncrement");
    if (value === undefined) return 1;
    const increment = Core.truncation(value);
    if (increment < 1 || increment > 1e9) throw Core.range("Integer out of range.");
    return increment;
  }

  static mode(options: Options, fallback: string): string {
    return options.string("roundingMode", MODES, fallback);
  }

  /** V8's `GetTemporalFractionalSecondDigitsOption`: a digit count, or `undefined` for auto. */
  static digits(options: Options): number | undefined {
    const value = options.get("fractionalSecondDigits");
    if (value === undefined) return undefined;
    if (typeof value !== "number") {
      if (Core.string(value) !== "auto")
        throw new RangeError("fractionalSecondDigits value is out of range.");
      return undefined;
    }
    if (!Number.isFinite(value))
      throw new RangeError("fractionalSecondDigits value is out of range.");
    const digits = Math.floor(value);
    if (digits < 0 || digits > 9)
      throw new RangeError("fractionalSecondDigits value is out of range.");
    return digits;
  }

  /** A `toString`'s rounding: `fractionalSecondDigits`, `roundingMode` and `smallestUnit`. */
  static rounding(options: Options): TemporalRecord {
    const out: TemporalRecord = {};
    const digits = Core.digits(options);
    if (digits !== undefined) out.fractionalSecondDigits = digits;
    out.roundingMode = Core.mode(options, "trunc");
    const smallest = Core.unit(options, "smallestUnit", false);
    Core.validate(smallest, "time");
    if (smallest !== undefined) out.smallestUnit = smallest;
    return out;
  }

  static calendarName(options: Options): string {
    return options.string("calendarName", ["auto", "always", "never", "critical"], "auto");
  }

  /** V8's `GetDifferenceSettingsWithoutChecks`. */
  static difference(value: unknown, method: string): TemporalRecord {
    const options = Options.object(value, method);
    const out: TemporalRecord = {};
    const largest = Core.unit(options, "largestUnit", false);
    if (largest !== undefined) out.largestUnit = largest;
    out.roundingIncrement = Core.increment(options);
    out.roundingMode = Core.mode(options, "trunc");
    const smallest = Core.unit(options, "smallestUnit", false);
    if (smallest !== undefined) out.smallestUnit = smallest;
    return out;
  }

  /** A `round` argument: a string is its smallest unit, otherwise an object. */
  static roundTo(
    value: unknown,
    method: string,
    missing: string,
    notObject: string,
    name = "smallestUnit",
  ): Options {
    if (value === undefined) throw Core.type(missing);
    if (typeof value === "string") return new Options({ [name]: value }, method);
    const object = Core.receiver(value);
    if (object === undefined) throw Core.type(notObject);
    return new Options(object, method);
  }

  /** V8's `ToTemporalDuration`. */
  duration(item: unknown): object {
    const own = Duration.brand.value(item);
    if (own !== undefined) return own;
    if (Core.receiver(item) === undefined) {
      if (typeof item !== "string")
        throw Core.type("Duration argument must be Duration or string.");
      return this.object(this.natives.temporalParse("Duration", item, null));
    }
    return this.natives.temporalMake("PartialDuration", Core.durationFields(item));
  }

  /** V8's `ToTemporalPartialDurationRecord`. */
  static durationFields(value: unknown): TemporalRecord {
    const item = Core.receiver(value);
    if (item === undefined) throw Core.type("Must provide a duration.");
    const out: TemporalRecord = {};
    for (const name of [
      "days",
      "hours",
      "microseconds",
      "milliseconds",
      "minutes",
      "months",
      "nanoseconds",
      "seconds",
      "weeks",
      "years",
    ]) {
      const value: unknown = Reflect.get(item, name);
      if (value === undefined) continue;
      const number = Core.integral(value);
      if (
        name !== "microseconds" &&
        name !== "nanoseconds" &&
        (number < -(2 ** 63) || number >= 2 ** 63)
      ) {
        throw Core.range("Duration field out of range.");
      }
      out[name] = number;
    }
    if (Object.keys(out).length === 0)
      throw Core.type("Did not provide any valid Duration fields.");
    return out;
  }

  /** V8's `ToTemporalInstant`. */
  instant(item: unknown): object {
    const own = Instant.brand.value(item);
    if (own !== undefined) return own;
    const zoned = ZonedDateTime.brand.value(item);
    if (zoned !== undefined)
      return this.object(this.natives.temporalCall("toInstant", zoned, undefined, undefined, {}));
    const text = Core.primitive(item);
    if (typeof text !== "string") throw Core.type("Instant argument must be Instant or string.");
    return this.object(this.natives.temporalParse("Instant", text, null));
  }

  /** An object the natives answered. */
  object(value: unknown): object {
    const object = Core.receiver(value);
    if (object === undefined) throw new TypeError("Temporal error: Internal error: no value.");
    return object;
  }

  /** V8's `ToTemporalTime`. */
  time(item: unknown, options: unknown, method: string): object {
    if (typeof item === "string") {
      const parsed = this.object(this.natives.temporalParse("PlainTime", item, null));
      Core.overflow(options, method);
      return parsed;
    }
    const object = Core.receiver(item);
    if (object === undefined) throw Core.type("Time-like argument must be object or string");
    const own = PlainTime.brand.value(item);
    if (own !== undefined) {
      Core.overflow(options, method);
      return own;
    }
    const from = PlainDateTime.brand.value(item) ?? ZonedDateTime.brand.value(item);
    if (from !== undefined) {
      Core.overflow(options, method);
      return this.object(this.natives.temporalCall("toPlainTime", from, undefined, undefined, {}));
    }
    const record = Core.time(object, false);
    record.overflow = Core.overflow(options, method);
    return this.natives.temporalMake("TimePartial", record);
  }

  /** V8's `ToTemporalDate`. */
  date(item: unknown, options: unknown, method: string): object {
    if (typeof item === "string") {
      this.natives.temporalParse("PlainDate", item, null);
      Core.overflow(options, method);
      return this.object(this.natives.temporalParse("PlainDate", item, {}));
    }
    const object = Core.receiver(item);
    if (object === undefined) throw Core.type("Date argument must be object or string.");
    const own = PlainDate.brand.value(item);
    if (own !== undefined) {
      Core.overflow(options, method);
      return own;
    }
    const from = ZonedDateTime.brand.value(item) ?? PlainDateTime.brand.value(item);
    if (from !== undefined) {
      Core.overflow(options, method);
      return this.object(this.natives.temporalCall("toPlainDate", from, undefined, undefined, {}));
    }
    const calendar = this.calendarOrIso(object);
    const record = this.fields(calendar, object, { day: true, month: true, year: true }, "none");
    record.overflow = Core.overflow(options, method);
    return this.natives.temporalMake("DatePartial", record);
  }

  /** V8's `ToTemporalDateTime`. */
  dateTime(item: unknown, options: unknown, method: string): object {
    if (typeof item === "string") {
      this.natives.temporalParse("PlainDateTime", item, null);
      Core.overflow(options, method);
      return this.object(this.natives.temporalParse("PlainDateTime", item, {}));
    }
    const object = Core.receiver(item);
    if (object === undefined) throw Core.type("DateTime argument must be object or string.");
    const own = PlainDateTime.brand.value(item);
    if (own !== undefined) {
      Core.overflow(options, method);
      return own;
    }
    const from = ZonedDateTime.brand.value(item);
    if (from !== undefined) {
      Core.overflow(options, method);
      return this.object(
        this.natives.temporalCall("toPlainDateTime", from, undefined, undefined, {}),
      );
    }
    const date = PlainDate.brand.value(item);
    if (date !== undefined) {
      Core.overflow(options, method);
      return this.object(
        this.natives.temporalCall("toPlainDateTime", date, undefined, undefined, {}),
      );
    }
    const calendar = this.calendarOrIso(object);
    const record = this.fields(
      calendar,
      object,
      { day: true, month: true, year: true, time: true },
      "none",
    );
    record.overflow = Core.overflow(options, method);
    return this.natives.temporalMake("DateTimePartial", record);
  }

  /** V8's `ToTemporalYearMonth`. */
  yearMonth(item: unknown, options: unknown, method: string): object {
    if (typeof item === "string") {
      this.natives.temporalParse("PlainYearMonth", item, null);
      Core.overflow(options, method);
      return this.object(this.natives.temporalParse("PlainYearMonth", item, {}));
    }
    const object = Core.receiver(item);
    if (object === undefined) throw Core.type("YearMonth argument must be object or string.");
    const own = PlainYearMonth.brand.value(item);
    if (own !== undefined) {
      Core.overflow(options, method);
      return own;
    }
    const calendar = this.calendarOrIso(object);
    const record = this.fields(calendar, object, { month: true, year: true }, "none");
    record.overflow = Core.overflow(options, method);
    return this.natives.temporalMake("YearMonthPartial", record);
  }

  /** V8's `ToTemporalMonthDay`. */
  monthDay(item: unknown, options: unknown, method: string): object {
    if (typeof item === "string") {
      this.natives.temporalParse("PlainMonthDay", item, null);
      Core.overflow(options, method);
      return this.object(this.natives.temporalParse("PlainMonthDay", item, {}));
    }
    const object = Core.receiver(item);
    if (object === undefined) throw Core.type("MonthDay argument must be object or string.");
    const own = PlainMonthDay.brand.value(item);
    if (own !== undefined) {
      Core.overflow(options, method);
      return own;
    }
    const calendar = this.calendarOrIso(object);
    const record = this.fields(calendar, object, { day: true, month: true, year: true }, "none");
    record.overflow = Core.overflow(options, method);
    return this.natives.temporalMake("MonthDayPartial", record);
  }

  /** V8's `ToTemporalZonedDateTime`. */
  zonedDateTime(item: unknown, options: unknown, method: string): object {
    if (typeof item === "string") {
      this.natives.temporalParse("ZonedDateTime", item, null);
      const read = Core.zoned(options, method);
      return this.object(this.natives.temporalParse("ZonedDateTime", item, read));
    }
    const object = Core.receiver(item);
    if (object === undefined) throw Core.type("ZonedDateTime argument must be object or string.");
    const own = ZonedDateTime.brand.value(item);
    if (own !== undefined) {
      Core.zoned(options, method);
      return own;
    }
    const calendar = this.calendarOrIso(object);
    const record = this.fields(
      calendar,
      object,
      { day: true, month: true, year: true, time: true, offset: true, timeZone: true },
      "timeZone",
    );
    Object.assign(record, Core.zoned(options, method));
    return this.natives.temporalMake("ZonedPartial", record);
  }

  /** V8's `GetTemporalRelativeToOptionHandleUndefined`: a date or zoned value, or `undefined`. */
  relativeTo(options: object): object | undefined {
    const value: unknown = Reflect.get(options, "relativeTo");
    if (value === undefined) return undefined;
    if (typeof value === "string")
      return this.object(this.natives.temporalParse("RelativeTo", value, null));
    const object = Core.receiver(value);
    if (object === undefined) throw Core.type("relativeTo must be object or string.");
    const zoned = ZonedDateTime.brand.value(value);
    if (zoned !== undefined) return zoned;
    const date = PlainDate.brand.value(value);
    if (date !== undefined) return date;
    const dateTime = PlainDateTime.brand.value(value);
    if (dateTime !== undefined) {
      return this.object(
        this.natives.temporalCall("toPlainDate", dateTime, undefined, undefined, {}),
      );
    }
    const calendar = this.calendarOrIso(object);
    const record = this.fields(
      calendar,
      object,
      { day: true, month: true, year: true, time: true, offset: true, timeZone: true },
      "none",
    );
    return this.natives.temporalMake("RelativePartial", record);
  }
}
