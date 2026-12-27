import type { Icu } from "../intl/icu";
import { Options } from "../intl/options";
import type { TemporalKind, TemporalSlots } from "./fields";
import type { KindName } from "./kind";
import { Instance } from "./made";
import type { Call, Make, Records, TemporalRecord } from "./natives";
import type { Laid } from "../../../../../../docs/spec/runtime/shim.yaml";

/** {@link Laid} */
export type Group = "date" | "time" | "datetime";

/** {@link Laid} */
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

/** {@link Laid} */
export const CLOCK = [
  "hour",
  "minute",
  "second",
  "millisecond",
  "microsecond",
  "nanosecond",
] as const;

/** {@link Laid} */
interface Conversion {
  op: Call;
  of: readonly KindName[];
}

/** {@link Laid} */
interface Dated {
  refused: string;
  partial: Make;
  wanted: Wanted;
  conversion?: Conversion;
}

const DATE = { day: true, month: true, year: true };

/** {@link Laid} */
const DATED: Record<"PlainDate" | "PlainDateTime" | "PlainYearMonth" | "PlainMonthDay", Dated> = {
  PlainDate: {
    refused: "Date argument must be object or string.",
    partial: "DatePartial",
    wanted: DATE,
    conversion: { op: "toPlainDate", of: ["ZonedDateTime", "PlainDateTime"] },
  },
  PlainDateTime: {
    refused: "DateTime argument must be object or string.",
    partial: "DateTimePartial",
    wanted: { ...DATE, time: true },
    conversion: { op: "toPlainDateTime", of: ["ZonedDateTime", "PlainDate"] },
  },
  PlainYearMonth: {
    refused: "YearMonth argument must be object or string.",
    partial: "YearMonthPartial",
    wanted: { month: true, year: true },
  },
  PlainMonthDay: {
    refused: "MonthDay argument must be object or string.",
    partial: "MonthDayPartial",
    wanted: DATE,
  },
};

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

/** {@link Laid} */
export class Core {
  constructor(
    readonly natives: Records,
    readonly icu: Icu,
  ) {}

  /** {@link Laid} */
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

  /** {@link Laid} */
  static text(value: unknown): string {
    return typeof value === "string" ? value : "";
  }

  /** {@link Laid} */
  static string(value: unknown): string {
    if (typeof value === "symbol") throw new TypeError("Cannot convert a Symbol value to a string");
    const text: unknown = Reflect.apply(String, undefined, [value]);
    return typeof text === "string" ? text : "";
  }

  /** {@link Laid} */
  calendarId(value: object): string {
    return Core.text(this.natives.temporalGet(value, "calendarId"));
  }

  static range(text: string): RangeError {
    return new RangeError(`Temporal error: ${text}`);
  }

  static type(text: string): TypeError {
    return new TypeError(`Temporal error: ${text}`);
  }

  /** {@link Laid} */
  static receiver(value: unknown): object | undefined {
    if ((typeof value === "object" && value !== null) || typeof value === "function") return value;
    return undefined;
  }

  /** {@link Laid} */
  static number(value: unknown): number {
    const primitive = Core.receiver(value) === undefined ? value : Core.primitive(value, "number");
    if (typeof primitive === "bigint")
      throw new TypeError("Cannot convert a BigInt value to a number");
    if (typeof primitive === "symbol")
      throw new TypeError("Cannot convert a Symbol value to a number");
    return Number(primitive);
  }

  /** {@link Laid} */
  static integral(value: unknown): number {
    const number = Core.number(value);
    if (!Number.isFinite(number) || Math.trunc(number) !== number)
      throw Core.range("Expected finite integer.");
    return number;
  }

  /** {@link Laid} */
  static truncation(value: unknown): number {
    const number = Core.number(value);
    if (!Number.isFinite(number)) throw Core.range("Expected finite integer.");
    return Math.trunc(number);
  }

  /** {@link Laid} */
  static truncationOrZero(value: unknown): number {
    return value === undefined ? 0 : Core.truncation(value);
  }

  /** {@link Laid} */
  static positive(value: unknown): number {
    const integer = Core.truncation(value);
    if (integer <= 0) throw Core.range("Expected positive integer.");
    return integer;
  }

  /** {@link Laid} */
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

  /** {@link Laid} */
  static branded(value: unknown, names: readonly KindName[]): object | undefined {
    const made = Instance.decode(value);
    return made !== undefined && names.includes(made.name) ? made.value : undefined;
  }

  /** {@link Laid} */
  static iso(year: number, month: number, day: number): void {
    const leap = year % 4 === 0 && (year % 100 !== 0 || year % 400 === 0);
    const days = [31, leap ? 29 : 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][month - 1] ?? 0;
    if (month < 1 || month > 12 || year < -(2 ** 31) || year >= 2 ** 31 || day < 1 || day > days)
      throw Core.range("Invalid ISO date.");
  }

  /** {@link Laid} */
  static clock(args: unknown[]): TemporalRecord {
    const out: TemporalRecord = {};
    CLOCK.forEach((name, place) => {
      out[name] = Core.truncationOrZero(args[place]);
    });
    return out;
  }

  /** {@link Laid} */
  static timed(clock: TemporalRecord): void {
    const maxima = [23, 59, 59, 999, 999, 999];
    const valid = CLOCK.every((name, place) => {
      const field = Number(clock[name]);
      return field >= 0 && field <= (maxima[place] ?? 0);
    });
    if (!valid) throw Core.range("Invalid time");
  }

  /** {@link Laid} */
  static amended(fields: unknown): object {
    const partial = Core.partial(fields);
    if (partial === undefined)
      throw Core.type("Argument to with() must contain some date/time fields.");
    return partial;
  }

  /** {@link Laid} */
  static bigint(value: unknown): bigint {
    const primitive = Core.receiver(value) === undefined ? value : Core.primitive(value);
    switch (typeof primitive) {
      case "bigint":
        return primitive;
      case "boolean":
        return primitive ? 1n : 0n;
      case "string":
        try {
          return BigInt(primitive);
        } catch {
          throw new SyntaxError(`Cannot convert ${primitive} to a BigInt`);
        }
      case "symbol":
        throw new TypeError("Cannot convert a Symbol value to a BigInt");
      default:
        throw new TypeError(`Cannot convert ${Core.string(primitive)} to a BigInt`);
    }
  }

  /** {@link Laid} */
  static checked(ns: bigint): bigint {
    const limit = 8_640_000_000_000_000_000_000n;
    if (ns < -limit || ns > limit) throw Core.range("Nanoseconds out of range.");
    return ns;
  }

  /** {@link Laid} */
  nanoseconds(ns: bigint): object {
    return this.natives.temporalMake("Instant", { ns: Core.checked(ns).toString() });
  }

  /** {@link Laid} */
  milliseconds(value: unknown): object {
    const ms = Core.number(value);
    if (!Number.isFinite(ms) || Math.trunc(ms) !== ms || ms < -(2 ** 63) || ms >= 2 ** 63) {
      throw Core.range("Expected finite integer.");
    }
    return this.natives.temporalMake("Milliseconds", { ms });
  }

  /** {@link Laid} */
  static monthCode(value: unknown): string {
    const code = Core.primitive(value);
    if (typeof code !== "string") throw Core.type("Month code out of range.");
    if (!/^M[0-9]{2}L?$/.test(code) || code === "M00") throw Core.range("Month code out of range.");
    return code;
  }

  /** {@link Laid} */
  offset(value: unknown): string {
    const offset = Core.primitive(value);
    if (typeof offset !== "string") throw Core.type("Offset must be string.");
    this.natives.temporalParse("Offset", offset);
    return offset;
  }

  /** {@link Laid} */
  timeZone(value: unknown): string {
    const zoned = Core.branded(value, ["ZonedDateTime"]);
    if (zoned !== undefined) return Core.text(this.natives.temporalGet(zoned, "timeZoneId"));
    if (typeof value !== "string")
      throw Core.type("Time zone must be string or ZonedDateTime object.");
    return Core.text(this.natives.temporalParse("TimeZone", value));
  }

  /** {@link Laid} */
  calendarOf(value: unknown): string | undefined {
    const held = Core.branded(value, [
      "PlainDate",
      "PlainDateTime",
      "PlainMonthDay",
      "PlainYearMonth",
      "ZonedDateTime",
    ]);
    return held === undefined ? undefined : this.calendarId(held);
  }

  /** {@link Laid} */
  calendar(value: unknown): string {
    const own = this.calendarOf(value);
    if (own !== undefined) return own;
    if (typeof value !== "string")
      throw Core.type("Calendar must be string or calendared Temporal object.");
    const id = Core.text(this.natives.temporalParse("Calendar", value));
    if (id === "") throw Core.range("Invalid calendar string");
    return id;
  }

  /** {@link Laid} */
  calendarOrIso(item: object): string {
    const own = this.calendarOf(item);
    if (own !== undefined) return own;
    const calendar: unknown = Reflect.get(item, "calendar");
    return calendar === undefined ? "iso8601" : this.calendar(calendar);
  }

  /** {@link Laid} */
  canonical(value: unknown): string {
    if (value === undefined) return "iso8601";
    if (typeof value !== "string") throw Core.type("Calendar must be string.");
    const id = Core.text(this.natives.temporalParse("CalendarName", value));
    if (id === "") throw new RangeError(`Temporal error: Unknown calendar type ${value}.`);
    return id;
  }

  /** {@link Laid} */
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

  /** {@link Laid} */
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

  /** {@link Laid} */
  static partial(value: unknown): object | undefined {
    const object = Core.receiver(value);
    if (object === undefined) return undefined;
    const temporal = Core.branded(object, [
      "PlainDate",
      "PlainDateTime",
      "PlainMonthDay",
      "PlainTime",
      "PlainYearMonth",
      "ZonedDateTime",
    ]);
    if (temporal !== undefined) return undefined;
    if (Reflect.get(object, "calendar") !== undefined) return undefined;
    return Reflect.get(object, "timeZone") === undefined ? object : undefined;
  }

  /** {@link Laid} */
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

  /** {@link Laid} */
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

  /** {@link Laid} */
  static zoned(options: unknown, method: string): TemporalRecord {
    return {
      disambiguation: Core.disambiguation(options, method),
      offsetOption: Core.offsetOption(options, "reject", method),
      overflow: Core.overflow(options, method),
    };
  }

  /** {@link Laid} */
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

  /** {@link Laid} */
  static validate(unit: string | undefined, group: Group, extra?: string): void {
    if (unit === undefined || unit === extra) return;
    if (unit === "auto") throw Core.range("Auto unit not allowed here");
    const date = DATE_UNITS.has(unit);
    if (date ? group === "time" : group === "date")
      throw Core.range("Found date unit, expect time unit");
  }

  /** {@link Laid} */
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

  /** {@link Laid} */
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

  /** {@link Laid} */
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

  /** {@link Laid} */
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

  /** {@link Laid} */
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

  /** {@link Laid} */
  duration(item: unknown): object {
    const own = Core.branded(item, ["Duration"]);
    if (own !== undefined) return own;
    if (Core.receiver(item) === undefined) {
      if (typeof item !== "string")
        throw Core.type("Duration argument must be Duration or string.");
      return this.object(this.natives.temporalParse("Duration", item));
    }
    return this.natives.temporalMake("PartialDuration", Core.durationFields(item));
  }

  /** {@link Laid} */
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

  /** {@link Laid} */
  instant(item: unknown): object {
    const own = Core.branded(item, ["Instant"]);
    if (own !== undefined) return own;
    const zoned = Core.branded(item, ["ZonedDateTime"]);
    if (zoned !== undefined) return this.object(this.natives.temporalCall("toInstant", zoned));
    const text = Core.primitive(item);
    if (typeof text !== "string") throw Core.type("Instant argument must be Instant or string.");
    return this.object(this.natives.temporalParse("Instant", text));
  }

  /** {@link Laid} */
  held(kind: KindName, item: unknown, options: unknown, method: string): object {
    switch (kind) {
      case "Duration":
        return this.duration(item);
      case "Instant":
        return this.instant(item);
      case "ZonedDateTime":
        return this.zonedDateTime(item, options, method);
      case "PlainTime":
        return this.time(item, options, method);
      default:
        return this.#dated(kind, item, options, method);
    }
  }

  /** {@link Laid} */
  object(value: unknown): object {
    const object = Core.receiver(value);
    if (object === undefined) throw new TypeError("Temporal error: Internal error: no value.");
    return object;
  }

  /** {@link Laid} */
  time(item: unknown, options: unknown, method: string): object {
    if (typeof item === "string") {
      const parsed = this.object(this.natives.temporalParse("PlainTime", item));
      Core.overflow(options, method);
      return parsed;
    }
    const object = Core.receiver(item);
    if (object === undefined) throw Core.type("Time-like argument must be object or string");
    const conversion: Conversion = { op: "toPlainTime", of: ["PlainDateTime", "ZonedDateTime"] };
    const held = this.#ready(object, "PlainTime", conversion, options, method);
    if (held !== undefined) return held;
    const record = Core.time(object, false);
    record.overflow = Core.overflow(options, method);
    return this.natives.temporalMake("TimePartial", record);
  }

  /** {@link Laid} */
  #ready(
    item: object,
    kind: KindName,
    conversion: Conversion | undefined,
    options: unknown,
    method: string,
  ): object | undefined {
    const own = Core.branded(item, [kind]);
    if (own !== undefined) {
      Core.overflow(options, method);
      return own;
    }
    if (conversion === undefined) return undefined;
    const from = Core.branded(item, conversion.of);
    if (from === undefined) return undefined;
    Core.overflow(options, method);
    return this.object(this.natives.temporalCall(conversion.op, from));
  }

  /** {@link Laid} */
  #dated(kind: keyof typeof DATED, item: unknown, options: unknown, method: string): object {
    if (typeof item === "string") {
      this.natives.temporalParse(kind, item);
      Core.overflow(options, method);
      return this.object(this.natives.temporalParse(kind, item, "compatible"));
    }
    const { refused, partial, wanted, conversion } = DATED[kind];
    const object = Core.receiver(item);
    if (object === undefined) throw Core.type(refused);
    const held = this.#ready(object, kind, conversion, options, method);
    if (held !== undefined) return held;
    const record = this.fields(this.calendarOrIso(object), object, wanted, "none");
    record.overflow = Core.overflow(options, method);
    return this.natives.temporalMake(partial, record);
  }

  /** {@link Laid} */
  zonedDateTime(item: unknown, options: unknown, method: string): object {
    if (typeof item === "string") {
      this.natives.temporalParse("ZonedDateTime", item);
      const { disambiguation, offsetOption } = Core.zoned(options, method);
      return this.object(
        this.natives.temporalParse("ZonedDateTime", item, disambiguation, offsetOption),
      );
    }
    const object = Core.receiver(item);
    if (object === undefined) throw Core.type("ZonedDateTime argument must be object or string.");
    const own = Core.branded(item, ["ZonedDateTime"]);
    if (own !== undefined) {
      Core.zoned(options, method);
      return own;
    }
    const record = this.#located(object, "timeZone");
    Object.assign(record, Core.zoned(options, method));
    return this.natives.temporalMake("ZonedPartial", record);
  }

  /** {@link Laid} */
  relativeTo(options: object): object | undefined {
    const value: unknown = Reflect.get(options, "relativeTo");
    if (value === undefined) return undefined;
    if (typeof value === "string")
      return this.object(this.natives.temporalParse("RelativeTo", value));
    const object = Core.receiver(value);
    if (object === undefined) throw Core.type("relativeTo must be object or string.");
    const own = Core.branded(value, ["ZonedDateTime", "PlainDate"]);
    if (own !== undefined) return own;
    const dateTime = Core.branded(value, ["PlainDateTime"]);
    if (dateTime !== undefined)
      return this.object(this.natives.temporalCall("toPlainDate", dateTime));
    return this.natives.temporalMake("RelativePartial", this.#located(object, "none"));
  }

  /** {@link Laid} */
  #located(object: object, required: "none" | "timeZone"): TemporalRecord {
    const wanted = { ...DATE, time: true, offset: true, timeZone: true };
    return this.fields(this.calendarOrIso(object), object, wanted, required);
  }
}
