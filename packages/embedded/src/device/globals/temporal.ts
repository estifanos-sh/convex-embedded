import type { Globals } from "./globals";
import { Builtins } from "./intl/builtins";
import { Icu } from "./intl/icu";
import { Locale } from "./intl/locale";
import { Core } from "./temporal/core";
import { Duration } from "./temporal/duration";
import { Instant } from "./temporal/instant";
import { PlainDate } from "./temporal/plain-date";
import { PlainDateTime } from "./temporal/plain-date-time";
import { PlainMonthDay } from "./temporal/plain-month-day";
import { PlainTime } from "./temporal/plain-time";
import { PlainYearMonth } from "./temporal/plain-year-month";
import { type Getter, Surface } from "./temporal/surface";
import { ZonedDateTime } from "./temporal/zoned-date-time";

/** The getters of a calendar date's day, in V8's order, as `[name, receiver check]`. */
const DAY: Getter[] = [
  ["day", "day"],
  ["dayOfWeek", "dayOfWeek"],
  ["dayOfYear", "dayOfYear"],
  ["weekOfYear", "weekOfYear"],
  ["yearOfWeek", "YearOfWeek"],
];

const SIZES: Getter[] = [
  ["daysInWeek", "daysInWeek"],
  ["daysInMonth", "daysInMonth"],
  ["daysInYear", "daysInYear"],
  ["monthsInYear", "monthsInYear"],
  ["inLeapYear", "inLeapYear"],
];

const TIME: Getter[] = [
  ["hour", "hour"],
  ["minute", "minute"],
  ["second", "second"],
  ["millisecond", "millisecond"],
  ["microsecond", "microsecond"],
  ["nanosecond", "nanosecond"],
];

const named = (names: string[]): Getter[] => names.map((name) => [name, name]);

/**
 * `Temporal` as Convex's V8 defines it (`src/init/bootstrapper.cc` `InitializeTemporal`), each class
 * computed with `temporal_rs` by `__native.intl`; `Temporal.Now` replaced as Convex replaces it
 * (`udf-runtime/src/00_temporal.ts`): its instant is `Date.now()`'s, its time zone `UTC`; and
 * `Date.prototype.toTemporalInstant`.
 */
export class Temporals {
  readonly core: Core;

  constructor(readonly globals: Globals) {
    const natives = globals.engine.natives.intl;
    this.core = new Core(natives, new Icu(natives, (value) => Locale.tag(value)));
  }

  install(): void {
    const core = this.core;
    const temporal = {};
    Builtins.tag(temporal, "Temporal");
    Builtins.method(temporal, "Now", {});

    const date = Surface.define(PlainDate, core, "PlainDate", 3);
    Surface.statics(date, [
      ["from", 1, (item, options) => PlainDate.from(core, item, options)],
      ["compare", 2, (one, two) => PlainDate.compare(core, one, two)],
    ]);
    Surface.layout(
      PlainDate.prototype,
      "Temporal.PlainDate",
      [...named(["era", "eraYear", "calendarId", "year", "month", "monthCode"]), ...DAY, ...SIZES],
      (self, check, name) => PlainDate.brand.read(self, check, name),
      [
        ["toPlainYearMonth", 0],
        ["toPlainMonthDay", 0],
        ["add", 1],
        ["subtract", 1],
        ["with", 1],
        ["withCalendar", 1],
        ["until", 1],
        ["since", 1],
        ["equals", 1],
        ["toPlainDateTime", 0],
        ["toZonedDateTime", 1],
        ["toString", 0],
        ["toLocaleString", 0],
        ["toJSON", 0],
        ["valueOf", 0],
      ],
    );
    Builtins.method(temporal, "PlainDate", date);

    const time = Surface.define(PlainTime, core, "PlainTime", 0);
    Surface.statics(time, [
      ["from", 1, (item, options) => PlainTime.from(core, item, options)],
      ["compare", 2, (one, two) => PlainTime.compare(core, one, two)],
    ]);
    Surface.layout(
      PlainTime.prototype,
      "Temporal.PlainTime",
      TIME,
      (self, check, name) => PlainTime.brand.read(self, check, name),
      [
        ["add", 1],
        ["subtract", 1],
        ["with", 1],
        ["until", 1],
        ["since", 1],
        ["round", 1],
        ["equals", 1],
        ["toLocaleString", 0],
        ["toString", 0],
        ["toJSON", 0],
        ["valueOf", 0],
      ],
    );
    Builtins.method(temporal, "PlainTime", time);

    const dateTime = Surface.define(PlainDateTime, core, "PlainDateTime", 3);
    Surface.statics(dateTime, [
      ["from", 1, (item, options) => PlainDateTime.from(core, item, options)],
      ["compare", 2, (one, two) => PlainDateTime.compare(core, one, two)],
    ]);
    Surface.layout(
      PlainDateTime.prototype,
      "Temporal.PlainDateTime",
      [
        ...named(["calendarId", "era", "eraYear", "year", "month", "monthCode", "day"]),
        ...TIME,
        ...DAY.slice(1),
        ...SIZES,
      ],
      (self, check, name) => PlainDateTime.brand.read(self, check, name),
      [
        ["with", 1],
        ["withCalendar", 1],
        ["withPlainTime", 0],
        ["add", 1],
        ["subtract", 1],
        ["until", 1],
        ["since", 1],
        ["round", 1],
        ["equals", 1],
        ["toLocaleString", 0],
        ["toJSON", 0],
        ["toString", 0],
        ["valueOf", 0],
        ["toZonedDateTime", 1],
        ["toPlainDate", 0],
        ["toPlainTime", 0],
      ],
    );
    Builtins.method(temporal, "PlainDateTime", dateTime);

    const zoned = Surface.define(ZonedDateTime, core, "ZonedDateTime", 2);
    Surface.statics(zoned, [
      ["from", 1, (item, options) => ZonedDateTime.from(core, item, options)],
      ["compare", 2, (one, two) => ZonedDateTime.compare(core, one, two)],
    ]);
    Surface.layout(
      ZonedDateTime.prototype,
      "Temporal.ZonedDateTime",
      [
        ["timeZoneId", "time_zone"],
        ...named(["calendarId", "era", "eraYear", "year", "month", "monthCode", "day"]),
        ...TIME,
        ["epochMilliseconds", "epochMilliseconds"],
        ["epochNanoseconds", "nanoseconds"],
        ...DAY.slice(1),
        ["hoursInDay", "hoursInDay"],
        ...SIZES,
        ["offsetNanoseconds", "offsetNanoseconds"],
        ["offset", "offset"],
      ],
      (self, check, name) => ZonedDateTime.read(self, check, name),
      [
        ["with", 1],
        ["withCalendar", 1],
        ["withPlainTime", 0],
        ["withTimeZone", 1],
        ["add", 1],
        ["subtract", 1],
        ["until", 1],
        ["since", 1],
        ["round", 1],
        ["equals", 1],
        ["toLocaleString", 0],
        ["toString", 0],
        ["toJSON", 0],
        ["valueOf", 0],
        ["startOfDay", 0],
        ["getTimeZoneTransition", 1],
        ["toInstant", 0],
        ["toPlainDate", 0],
        ["toPlainTime", 0],
        ["toPlainDateTime", 0],
      ],
    );
    Builtins.method(temporal, "ZonedDateTime", zoned);

    const duration = Surface.define(Duration, core, "Duration", 0);
    Surface.statics(duration, [
      ["from", 1, (item) => Duration.from(core, item)],
      ["compare", 2, (one, two, options) => Duration.compare(core, one, two, options)],
    ]);
    Surface.layout(
      Duration.prototype,
      "Temporal.Duration",
      named([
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
      ]),
      (self, check, name) => Duration.brand.read(self, check, name),
      [
        ["with", 1],
        ["negated", 0],
        ["abs", 0],
        ["add", 1],
        ["subtract", 1],
        ["round", 1],
        ["total", 1],
        ["toLocaleString", 0],
        ["toString", 0],
        ["toJSON", 0],
        ["valueOf", 0],
      ],
    );
    Builtins.method(temporal, "Duration", duration);

    const instant = Surface.define(Instant, core, "Instant", 1);
    Surface.statics(instant, [
      ["from", 1, (item) => Instant.from(core, item)],
      ["fromEpochMilliseconds", 1, (ms) => Instant.fromEpochMilliseconds(core, ms)],
      ["fromEpochNanoseconds", 1, (ns) => Instant.fromEpochNanoseconds(core, ns)],
      ["compare", 2, (one, two) => Instant.compare(core, one, two)],
    ]);
    Surface.layout(
      Instant.prototype,
      "Temporal.Instant",
      named(["epochMilliseconds", "epochNanoseconds"]),
      (self, check, name) => Instant.read(self, check, name),
      [
        ["add", 1],
        ["subtract", 1],
        ["until", 1],
        ["since", 1],
        ["round", 1],
        ["equals", 1],
        ["toLocaleString", 0],
        ["toString", 0],
        ["toJSON", 0],
        ["valueOf", 0],
        ["toZonedDateTimeISO", 1],
      ],
    );
    Builtins.method(temporal, "Instant", instant);

    const yearMonth = Surface.define(PlainYearMonth, core, "PlainYearMonth", 2);
    Surface.statics(yearMonth, [
      ["from", 1, (item, options) => PlainYearMonth.from(core, item, options)],
      ["compare", 2, (one, two) => PlainYearMonth.compare(core, one, two)],
    ]);
    Surface.layout(
      PlainYearMonth.prototype,
      "Temporal.PlainYearMonth",
      named([
        "calendarId",
        "era",
        "eraYear",
        "year",
        "month",
        "monthCode",
        "daysInYear",
        "daysInMonth",
        "monthsInYear",
        "inLeapYear",
      ]),
      (self, check, name) => PlainYearMonth.brand.read(self, check, name),
      [
        ["with", 1],
        ["add", 1],
        ["subtract", 1],
        ["until", 1],
        ["since", 1],
        ["equals", 1],
        ["toLocaleString", 0],
        ["toString", 0],
        ["toJSON", 0],
        ["valueOf", 0],
        ["toPlainDate", 1],
      ],
    );
    Builtins.method(temporal, "PlainYearMonth", yearMonth);

    const monthDay = Surface.define(PlainMonthDay, core, "PlainMonthDay", 2, "PlainYearMonth");
    Surface.statics(monthDay, [
      ["from", 1, (item, options) => PlainMonthDay.from(core, item, options)],
    ]);
    Surface.layout(
      PlainMonthDay.prototype,
      "Temporal.PlainMonthDay",
      named(["calendarId", "monthCode", "day"]),
      (self, check, name) => PlainMonthDay.brand.read(self, check, name),
      [
        ["with", 1],
        ["equals", 1],
        ["toLocaleString", 0],
        ["toString", 0],
        ["toJSON", 0],
        ["valueOf", 0],
        ["toPlainDate", 1],
      ],
    );
    Builtins.method(temporal, "PlainMonthDay", monthDay);

    Builtins.method(globalThis, "Temporal", temporal);
    this.now(temporal);
    this.date();
  }

  /**
   * `Temporal.Now` as Convex replaces it: its own functions over the run's clock, `timeZoneId`
   * V8's (the default time zone, `UTC`), and no enumerable keys.
   */
  private now(temporal: object): void {
    const core = this.core;
    const clock = Date.now;
    const instant = (): Instant =>
      Instant.fromEpochMilliseconds(core, Reflect.apply(clock, Date, []));
    const zoned = (timeZone: unknown = "UTC"): unknown =>
      Temporals.invoke(instant(), "toZonedDateTimeISO", [timeZone]);
    const part =
      (name: string) =>
      (timeZone: unknown = "UTC"): unknown =>
        Temporals.invoke(zoned(timeZone), name, []);
    const functions: Array<[string, (...args: never[]) => unknown]> = [
      ["instant", instant],
      ["timeZoneId", (): string => "UTC"],
      ["plainDateTimeISO", part("toPlainDateTime")],
      ["zonedDateTimeISO", zoned],
      ["plainDateISO", part("toPlainDate")],
      ["plainTimeISO", part("toPlainTime")],
    ];
    const now = {};
    for (const [name, body] of functions) {
      Object.defineProperty(now, name, {
        value: Builtins.named(body, name, 0),
        writable: true,
        configurable: true,
      });
    }
    Builtins.tag(now, "Temporal.Now");
    Reflect.set(temporal, "Now", now);
  }

  /** `value[name](...args)`, looked up when called as Convex's `Temporal.Now` does. */
  private static invoke(value: unknown, name: string, args: unknown[]): unknown {
    const target = Core.receiver(value) ?? {};
    const method: unknown = Reflect.get(target, name);
    if (typeof method !== "function") throw new TypeError(`${name} is not a function`);
    return Reflect.apply(method, target, args);
  }

  /** `Date.prototype.toTemporalInstant` (V8's `DatePrototypeToTemporalInstant`). */
  private date(): void {
    const core = this.core;
    const getTime: unknown = Reflect.get(Date.prototype, "getTime");
    const toTemporalInstant = function (this: unknown): Instant {
      let time: number;
      try {
        if (typeof getTime !== "function") throw new TypeError("getTime");
        time = Number(Reflect.apply(getTime, this, []));
      } catch {
        throw Builtins.incompatible("Date.prototype.toTemporalInstant", this);
      }
      if (!Number.isFinite(time)) {
        throw new RangeError(
          `The number ${time} cannot be converted to a BigInt because it is not an integer`,
        );
      }
      return Instant.made(core, Instant.nanoseconds(core, BigInt(time) * 1_000_000n));
    };
    Builtins.method(
      Date.prototype,
      "toTemporalInstant",
      Builtins.named(toTemporalInstant, "toTemporalInstant", 0),
    );
  }
}
