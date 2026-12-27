import { DurationFormat } from "../intl/duration";
import { Options } from "../intl/options";
import { CLOCK, Core } from "./core";
import type { Kind, KindName } from "./kind";
import type { Made } from "./made";
import { type Call, DURATION_FIELDS, type Get, type TemporalRecord } from "./natives";
import type { Laid } from "../../../../../../docs/spec/runtime/shim.yaml";

/** {@link Laid} */
export type Getter = Get | [name: Get, check: string];

/** {@link Laid} */
export type Body = (made: Made, first: unknown, second: unknown, self: unknown) => unknown;

type Shared =
  | "add"
  | "subtract"
  | "until"
  | "since"
  | "equals"
  | "withCalendar"
  | "withPlainTime"
  | "toString"
  | "toLocaleString"
  | "toJSON"
  | "valueOf";

type Method = Shared | [name: string, length: number, body: Body];

type Static = [
  name: string,
  length: number,
  body: (first: unknown, second: unknown, third: unknown) => unknown,
];

/** {@link Laid} */
interface Shape {
  length: number;
  refused?: string;
  construct: (core: Core, args: unknown[]) => object;
  statics: (kind: Kind) => Static[];
  getters: Getter[];
  methods: Method[];
}

/** {@link Laid} */
export const shared: Record<Shared, [length: number, body?: Body]> = {
  add: [1, (made, duration, options) => made.added("add", duration, options)],
  subtract: [1, (made, duration, options) => made.added("subtract", duration, options)],
  until: [1, (made, other, options) => made.differ("until", other, options)],
  since: [1, (made, other, options) => made.differ("since", other, options)],
  equals: [1, (made, other) => made.equals(other)],
  withCalendar: [1, (made, calendar) => made.recalendared(calendar)],
  withPlainTime: [0, (made, time) => made.timed(time)],
  toString: [0, (made, options) => made.named(options)],
  toLocaleString: [0, (made, locales, options, self) => made.localized(self, locales, options)],
  toJSON: [0, (made) => made.json()],
  valueOf: [0],
};

const converted = (op: Call, kind: KindName): Method => [op, 0, (made) => made.result(kind, op)];

const from = (kind: Kind): Static => ["from", 1, (item, options) => kind.from(item, options)];

const ordered = (kind: Kind): Static[] => [
  from(kind),
  ["compare", 2, (one, two) => kind.compare(one, two)],
];

const DATE = { day: true, month: true, year: true };
const ERA: Get[] = ["era", "eraYear"];
const YEAR: Get[] = ["year", "month", "monthCode"];
const WEEK: Getter[] = ["dayOfWeek", "dayOfYear", "weekOfYear", ["yearOfWeek", "YearOfWeek"]];
const SIZES: Get[] = ["daysInWeek", "daysInMonth", "daysInYear", "monthsInYear", "inLeapYear"];
const SUMS: Shared[] = ["add", "subtract"];
const SPANS: Shared[] = ["until", "since"];
const TEXTS: Shared[] = ["toLocaleString", "toString", "toJSON", "valueOf"];

/** {@link Laid} */
function zonedDate(made: Made, item: unknown): object {
  const core = made.core;
  let timeZone: string;
  let time: unknown;
  const object = Core.receiver(item);
  if (object !== undefined) {
    const zone: unknown = Reflect.get(object, "timeZone");
    if (zone === undefined) {
      timeZone = core.timeZone(object);
    } else {
      timeZone = core.timeZone(zone);
      time = Reflect.get(object, "plainTime");
    }
  } else {
    timeZone = core.timeZone(item);
  }
  const held = made.optional(time, "Temporal.PlainDate.toZonedDateTime");
  return made.result("ZonedDateTime", "toZonedDateTime", held, { timeZone });
}

/** {@link Laid} */
function relative(core: Core, options: unknown): object | undefined {
  if (options === undefined) return undefined;
  const object = Core.receiver(options);
  if (object === undefined)
    throw new TypeError("Temporal error: Option must be object: relativeTo.");
  return core.relativeTo(object);
}

/** {@link Laid} */
function durationWith(made: Made, fields: unknown): object {
  const record = Core.durationFields(fields);
  for (const name of DURATION_FIELDS) {
    if (record[name] === undefined)
      record[name] = Number(made.core.natives.temporalGet(made.value, name));
  }
  const value = made.core.natives.temporalMake("PartialDuration", record);
  return made.kind.wrap(value);
}

/** {@link Laid} */
function durationRound(made: Made, roundTo: unknown): object {
  const options = Core.roundTo(
    roundTo,
    made.method("round"),
    "Must specify a roundTo parameter.",
    "roundTo must be an object.",
  );
  const record: TemporalRecord = {};
  const largest = Core.unit(options, "largestUnit", false);
  if (largest !== undefined) record.largestUnit = largest;
  const relativeTo = made.core.relativeTo(options.object);
  record.roundingIncrement = Core.increment(options);
  record.roundingMode = Core.mode(options, "halfExpand");
  const smallest = Core.unit(options, "smallestUnit", false);
  Core.validate(smallest, "datetime");
  if (smallest !== undefined) record.smallestUnit = smallest;
  return made.result("Duration", "round", undefined, record, relativeTo);
}

/** {@link Laid} */
function durationTotal(made: Made, totalOf: unknown): unknown {
  const options = Core.roundTo(
    totalOf,
    made.method("total"),
    "Must specify a totalOf parameter",
    "totalOf must be an object.",
    "unit",
  );
  const relativeTo = made.core.relativeTo(options.object);
  const unit = Core.unit(options, "unit", true) ?? "nanosecond";
  Core.validate(unit, "datetime");
  return made.ask("total", undefined, { unit }, relativeTo);
}

/** {@link Laid} */
function instantRound(made: Made, roundTo: unknown): object {
  const method = made.method("round");
  if (roundTo === undefined) throw Core.type("Must specify a roundTo parameter.");
  const options =
    typeof roundTo === "string"
      ? new Options({ smallestUnit: roundTo }, method)
      : Options.object(roundTo, method);
  return made.roundedBy(options);
}

/** {@link Laid} */
function instantText(made: Made, options: unknown): unknown {
  const read = Options.object(options, made.method("toString"));
  const record: TemporalRecord = {};
  const digits = Core.digits(read);
  if (digits !== undefined) record.fractionalSecondDigits = digits;
  record.roundingMode = Core.mode(read, "trunc");
  const smallest = Core.unit(read, "smallestUnit", false);
  const zone = read.get("timeZone");
  Core.validate(smallest, "time");
  if (smallest === "hour") throw new RangeError("smallestUnit value is out of range.");
  if (smallest !== undefined) record.smallestUnit = smallest;
  if (zone !== undefined) record.timeZone = made.core.timeZone(zone);
  return made.ask("toString", undefined, record);
}

/** {@link Laid} */
function zonedWith(made: Made, fields: unknown, options: unknown): object {
  const method = made.method("with");
  const record = made.partial(fields, { ...DATE, time: true, offset: true });
  record.disambiguation = Core.disambiguation(options, method);
  record.offsetOption = Core.offsetOption(options, "prefer", method);
  record.overflow = Core.overflow(options, method);
  return made.result("ZonedDateTime", "with", undefined, record);
}

/** {@link Laid} */
function zonedText(made: Made, options: unknown): unknown {
  const read = Options.object(options, made.method("toString"));
  const record: TemporalRecord = { calendarName: Core.calendarName(read) };
  const digits = Core.digits(read);
  if (digits !== undefined) record.fractionalSecondDigits = digits;
  record.offset = read.string("offset", ["auto", "never"], "auto");
  record.roundingMode = Core.mode(read, "trunc");
  const smallest = Core.unit(read, "smallestUnit", false);
  record.timeZoneName = read.string("timeZoneName", ["auto", "never", "critical"], "auto");
  Core.validate(smallest, "time");
  if (smallest === "hour") throw Core.range("smallestUnit cannot be Hour.");
  if (smallest !== undefined) record.smallestUnit = smallest;
  return made.ask("toString", undefined, record);
}

/** {@link Laid} */
function transition(made: Made, direction: unknown): object | null {
  const method = made.method("getTimeZoneTransition");
  if (direction === undefined) throw Core.type("Must specify a direction parameter.");
  let options: Options;
  if (typeof direction === "string") {
    options = new Options({ direction }, method);
  } else {
    const object = Core.receiver(direction);
    if (object === undefined) throw Core.type("directionParam must be object or string.");
    options = new Options(object, method);
  }
  const value = options.get("direction");
  const chosen = value === undefined ? "undefined" : Core.string(value);
  if (chosen !== "next" && chosen !== "previous") {
    throw new RangeError(`Value ${chosen} out of range for ${method} options property direction`);
  }
  const next = made.ask("transition", undefined, { direction: chosen });
  return next === null ? null : made.kind.wrap(made.core.object(next));
}

/** {@link Laid} */
export const shapes: Record<KindName, Shape> = {
  PlainDate: {
    length: 3,
    construct: (core, [isoYear, isoMonth, isoDay, calendar]) => {
      const year = Core.truncation(isoYear);
      const month = Core.truncation(isoMonth);
      const day = Core.truncation(isoDay);
      const id = core.canonical(calendar);
      Core.iso(year, month, day);
      return core.natives.temporalMake("PlainDate", { year, month, day, calendar: id });
    },
    statics: ordered,
    getters: [...ERA, "calendarId", ...YEAR, "day", ...WEEK, ...SIZES],
    methods: [
      converted("toPlainYearMonth", "PlainYearMonth"),
      converted("toPlainMonthDay", "PlainMonthDay"),
      ...SUMS,
      ["with", 1, (made, fields, options) => made.with(fields, options, DATE)],
      "withCalendar",
      ...SPANS,
      "equals",
      [
        "toPlainDateTime",
        0,
        (made, time) => {
          const held = made.optional(time, "Temporal.PlainDate.toPlainDateTime");
          return made.result("PlainDateTime", "toPlainDateTime", held);
        },
      ],
      ["toZonedDateTime", 1, zonedDate],
      "toString",
      "toLocaleString",
      "toJSON",
      "valueOf",
    ],
  },
  PlainTime: {
    length: 0,
    construct: (core, [hour, minute, second, millisecond, microsecond, nanosecond]) => {
      const clock = Core.clock([hour, minute, second, millisecond, microsecond, nanosecond]);
      Core.timed(clock);
      return core.natives.temporalMake("PlainTime", clock);
    },
    statics: ordered,
    getters: [...CLOCK],
    methods: [
      ...SUMS,
      [
        "with",
        1,
        (made, fields, options) => {
          const record = Core.time(Core.amended(fields), true);
          record.overflow = Core.overflow(options, made.method("with"));
          return made.result("PlainTime", "with", undefined, record);
        },
      ],
      ...SPANS,
      ["round", 1, (made, roundTo) => made.rounded(roundTo)],
      "equals",
      "toLocaleString",
      ["toString", 0, (made, options) => made.precise(options)],
      "toJSON",
      "valueOf",
    ],
  },
  PlainDateTime: {
    length: 3,
    construct: (core, [isoYear, isoMonth, isoDay, h, min, sec, ms, us, ns, calendar]) => {
      const year = Core.truncation(isoYear);
      const month = Core.truncation(isoMonth);
      const day = Core.truncation(isoDay);
      const clock = Core.clock([h, min, sec, ms, us, ns]);
      const id = core.canonical(calendar);
      Core.iso(year, month, day);
      Core.timed(clock);
      const record = { ...clock, year, month, day, calendar: id };
      return core.natives.temporalMake("PlainDateTime", record);
    },
    statics: ordered,
    getters: ["calendarId", ...ERA, ...YEAR, "day", ...CLOCK, ...WEEK, ...SIZES],
    methods: [
      ["with", 1, (made, fields, options) => made.with(fields, options, { ...DATE, time: true })],
      "withCalendar",
      "withPlainTime",
      ...SUMS,
      ...SPANS,
      ["round", 1, (made, roundTo) => made.rounded(roundTo, "day")],
      "equals",
      "toLocaleString",
      "toJSON",
      [
        "toString",
        0,
        (made, options) => {
          const read = Options.object(options, "Temporal.DateTime.prototype.toString");
          const calendarName = Core.calendarName(read);
          const record = Core.rounding(read);
          record.calendarName = calendarName;
          return made.ask("toString", undefined, record);
        },
      ],
      "valueOf",
      [
        "toZonedDateTime",
        1,
        (made, timeZone, options) => {
          const zone = made.core.timeZone(timeZone);
          const disambiguation = Core.disambiguation(options, made.method("toZonedDateTime"));
          const record = { timeZone: zone, disambiguation };
          return made.result("ZonedDateTime", "toZonedDateTime", undefined, record);
        },
      ],
      converted("toPlainDate", "PlainDate"),
      converted("toPlainTime", "PlainTime"),
    ],
  },
  ZonedDateTime: {
    length: 2,
    construct: (core, [epochNanoseconds, timeZone, calendar]) => {
      const ns = Core.checked(Core.bigint(epochNanoseconds));
      if (typeof timeZone !== "string") throw Core.type("Time zone must be string");
      const zone = Core.text(core.natives.temporalParse("TimeZoneIdentifier", timeZone));
      const id = core.canonical(calendar);
      const record = { ns: ns.toString(), timeZone: zone, calendar: id };
      return core.natives.temporalMake("ZonedDateTime", record);
    },
    statics: ordered,
    getters: [
      ["timeZoneId", "time_zone"],
      "calendarId",
      ...ERA,
      ...YEAR,
      "day",
      ...CLOCK,
      "epochMilliseconds",
      ["epochNanoseconds", "nanoseconds"],
      ...WEEK,
      "hoursInDay",
      ...SIZES,
      "offsetNanoseconds",
      "offset",
    ],
    methods: [
      ["with", 1, zonedWith],
      "withCalendar",
      "withPlainTime",
      [
        "withTimeZone",
        1,
        (made, timeZone) => {
          const record = { timeZone: made.core.timeZone(timeZone) };
          return made.result("ZonedDateTime", "withTimeZone", undefined, record);
        },
      ],
      ...SUMS,
      ["until", 1, (made, other, options) => made.differ("until", other, options, "since")],
      "since",
      ["round", 1, (made, roundTo) => made.rounded(roundTo, "day")],
      "equals",
      "toLocaleString",
      ["toString", 0, zonedText],
      "toJSON",
      "valueOf",
      converted("startOfDay", "ZonedDateTime"),
      ["getTimeZoneTransition", 1, transition],
      converted("toInstant", "Instant"),
      converted("toPlainDate", "PlainDate"),
      converted("toPlainTime", "PlainTime"),
      converted("toPlainDateTime", "PlainDateTime"),
    ],
  },
  Duration: {
    length: 0,
    construct: (core, args) => {
      const record: TemporalRecord = {};
      DURATION_FIELDS.forEach((name, at) => {
        const value = args[at];
        if (value === undefined) return;
        const number = Core.integral(value);
        if (at < 8 && (number < -(2 ** 63) || number >= 2 ** 63))
          throw Core.range("Integer out of range.");
        record[name] = number;
      });
      return core.natives.temporalMake("Duration", record);
    },
    statics: (kind) => [
      from(kind),
      [
        "compare",
        2,
        (one, two, options) => {
          const core = kind.temporals.core;
          const left = core.duration(one);
          const right = core.duration(two);
          return core.natives.temporalCall("compare", left, right, relative(core, options));
        },
      ],
    ],
    getters: [...DURATION_FIELDS, "sign", "blank"],
    methods: [
      ["with", 1, durationWith],
      converted("negated", "Duration"),
      converted("abs", "Duration"),
      ["add", 1, (made, other) => made.result("Duration", "add", made.core.duration(other))],
      [
        "subtract",
        1,
        (made, other) => made.result("Duration", "subtract", made.core.duration(other)),
      ],
      ["round", 1, durationRound],
      ["total", 1, durationTotal],
      [
        "toLocaleString",
        0,
        (made, locales, options, self) =>
          DurationFormat.localized(
            made.core.icu,
            made.core.object(self),
            locales,
            options,
            made.method("toLocaleString"),
          ),
      ],
      ["toString", 0, (made, options) => made.precise(options)],
      "toJSON",
      "valueOf",
    ],
  },
  Instant: {
    length: 1,
    construct: (core, [epochNanoseconds]) => core.nanoseconds(Core.bigint(epochNanoseconds)),
    statics: (kind) => [
      from(kind),
      ["fromEpochMilliseconds", 1, (ms) => kind.wrap(kind.temporals.core.milliseconds(ms))],
      [
        "fromEpochNanoseconds",
        1,
        (ns) => kind.wrap(kind.temporals.core.nanoseconds(Core.bigint(ns))),
      ],
      ["compare", 2, (one, two) => kind.compare(one, two)],
    ],
    getters: ["epochMilliseconds", "epochNanoseconds"],
    methods: [
      ...SUMS,
      ...SPANS,
      ["round", 1, instantRound],
      "equals",
      "toLocaleString",
      ["toString", 0, instantText],
      "toJSON",
      "valueOf",
      [
        "toZonedDateTimeISO",
        1,
        (made, timeZone) => {
          const record = { timeZone: made.core.timeZone(timeZone) };
          return made.result("ZonedDateTime", "toZonedDateTimeISO", undefined, record);
        },
      ],
    ],
  },
  PlainYearMonth: {
    length: 2,
    construct: (core, [isoYear, isoMonth, calendar, referenceIsoDay]) => {
      const year = Core.truncation(isoYear);
      const month = Core.truncation(isoMonth);
      const id = core.canonical(calendar);
      const day = referenceIsoDay === undefined ? 1 : Core.truncation(referenceIsoDay);
      Core.iso(year, month, day);
      return core.natives.temporalMake("PlainYearMonth", { year, month, day, calendar: id });
    },
    statics: ordered,
    getters: [
      "calendarId",
      ...ERA,
      ...YEAR,
      "daysInYear",
      "daysInMonth",
      "monthsInYear",
      "inLeapYear",
    ],
    methods: [
      [
        "with",
        1,
        (made, fields, options) => made.with(fields, options, { month: true, year: true }),
      ],
      ...SUMS,
      ...SPANS,
      "equals",
      ...TEXTS,
      ["toPlainDate", 1, (made, item) => made.plainDate(item, { day: true })],
    ],
  },
  PlainMonthDay: {
    length: 2,
    refused: "PlainYearMonth",
    construct: (core, [isoMonth, isoDay, calendar, referenceIsoYear]) => {
      const month = Core.truncation(isoMonth);
      const day = Core.truncation(isoDay);
      const id = core.canonical(calendar);
      const year = referenceIsoYear === undefined ? 1972 : Core.truncation(referenceIsoYear);
      Core.iso(year, month, day);
      return core.natives.temporalMake("PlainMonthDay", { year, month, day, calendar: id });
    },
    statics: (kind) => [from(kind)],
    getters: ["calendarId", "monthCode", "day"],
    methods: [
      [
        "with",
        1,
        (made, fields, options) =>
          made.with(fields, options, DATE, "Temporal.PlainYearMonth.prototype.with"),
      ],
      "equals",
      ...TEXTS,
      ["toPlainDate", 1, (made, item) => made.plainDate(item, { year: true })],
    ],
  },
};
