// The order `Temporal` reads its arguments and options in, observed through proxies, and the
// errors it throws for each kind of bad option, answered as Convex's V8 answers them.
import { each, query } from "./lib.ts";

const T = (globalThis as unknown as { Temporal: Record<string, any> }).Temporal;

/** What `run` reads of the objects `watch` makes, in order. */
const reads = (run: (watch: (name: string, target: object) => any) => unknown): unknown => {
  const log: string[] = [];
  const watch = (name: string, target: object) =>
    new Proxy(target, {
      get(inner: any, key) {
        log.push(`get ${name}.${String(key)}`);
        const value = inner[key];
        if (typeof value === "number" || typeof value === "string") {
          return {
            valueOf: () => {
              log.push(`valueOf ${name}.${String(key)}`);
              return value;
            },
            toString: () => {
              log.push(`toString ${name}.${String(key)}`);
              return String(value);
            },
          };
        }
        return value;
      },
      has(inner: any, key) {
        log.push(`has ${name}.${String(key)}`);
        return key in inner;
      },
    });
  let outcome: unknown;
  try {
    outcome = String(run(watch));
  } catch (error) {
    outcome = `${(error as Error).name}: ${(error as Error).message}`;
  }
  return [outcome, log];
};

const DATE_BAG = {
  year: 2024,
  month: 5,
  monthCode: "M05",
  day: 3,
  hour: 4,
  minute: 5,
  second: 6,
  millisecond: 7,
  microsecond: 8,
  nanosecond: 9,
  offset: "+00:00",
  timeZone: "UTC",
  calendar: "iso8601",
  era: "ce",
  eraYear: 2024,
};

export const orders = query(() =>
  each([
    () =>
      reads((watch) =>
        T.PlainDate.from(watch("bag", { ...DATE_BAG }), watch("options", { overflow: "reject" })),
      ),
    () => reads((watch) => T.PlainDate.from(watch("bag", { ...DATE_BAG, calendar: "gregory" }))),
    () =>
      reads((watch) =>
        T.PlainDateTime.from(
          watch("bag", { ...DATE_BAG }),
          watch("options", { overflow: "constrain" }),
        ),
      ),
    () =>
      reads((watch) =>
        T.ZonedDateTime.from(
          watch("bag", { ...DATE_BAG }),
          watch("options", { disambiguation: "earlier", offset: "use", overflow: "constrain" }),
        ),
      ),
    () => reads((watch) => T.PlainYearMonth.from(watch("bag", { ...DATE_BAG }))),
    () => reads((watch) => T.PlainMonthDay.from(watch("bag", { ...DATE_BAG }))),
    () => reads((watch) => T.PlainTime.from(watch("bag", { ...DATE_BAG }))),
    () =>
      reads((watch) =>
        T.Duration.from(
          watch("bag", {
            years: 1,
            months: 2,
            weeks: 3,
            days: 4,
            hours: 5,
            minutes: 6,
            seconds: 7,
            milliseconds: 8,
            microseconds: 9,
            nanoseconds: 10,
          }),
        ),
      ),
    () =>
      reads((watch) =>
        new T.PlainDate(2024, 1, 1).with(
          watch("bag", { day: 2, year: 2025 }),
          watch("options", { overflow: "reject" }),
        ),
      ),
    () =>
      reads((watch) =>
        new T.PlainDate(2024, 1, 1).until(
          "2025-01-01",
          watch("options", {
            largestUnit: "month",
            roundingIncrement: 1,
            roundingMode: "ceil",
            smallestUnit: "day",
          }),
        ),
      ),
    () =>
      reads((watch) =>
        new T.PlainDate(2024, 1, 1).add({ days: 1 }, watch("options", { overflow: "reject" })),
      ),
    () =>
      reads((watch) =>
        new T.PlainDate(2024, 1, 1).toString(watch("options", { calendarName: "always" })),
      ),
    () =>
      reads((watch) =>
        new T.PlainDateTime(2024, 1, 1).toString(
          watch("options", {
            calendarName: "always",
            fractionalSecondDigits: 3,
            roundingMode: "ceil",
            smallestUnit: "second",
          }),
        ),
      ),
    () =>
      reads((watch) =>
        T.ZonedDateTime.from("2024-01-01T00:00[UTC]").toString(
          watch("options", {
            calendarName: "always",
            fractionalSecondDigits: 3,
            offset: "never",
            roundingMode: "ceil",
            smallestUnit: "second",
            timeZoneName: "never",
          }),
        ),
      ),
    () =>
      reads((watch) =>
        T.Instant.from("2024-01-01T00:00Z").toString(
          watch("options", {
            fractionalSecondDigits: 3,
            roundingMode: "ceil",
            smallestUnit: "second",
            timeZone: "UTC",
          }),
        ),
      ),
    () =>
      reads((watch) =>
        T.Instant.from("2024-01-01T00:00Z").round(
          watch("options", { roundingIncrement: 1, roundingMode: "ceil", smallestUnit: "second" }),
        ),
      ),
    () =>
      reads((watch) =>
        T.Duration.from("PT25H").round(
          watch("options", {
            largestUnit: "day",
            relativeTo: "2024-01-01",
            roundingIncrement: 1,
            roundingMode: "ceil",
            smallestUnit: "hour",
          }),
        ),
      ),
    () =>
      reads((watch) =>
        T.Duration.from("PT25H").total(
          watch("options", { relativeTo: "2024-01-01", unit: "hour" }),
        ),
      ),
    () =>
      reads((watch) =>
        T.Duration.from("PT25H").round(
          watch("options", {
            relativeTo: watch("relativeTo", { ...DATE_BAG }),
            smallestUnit: "hour",
          }),
        ),
      ),
    () =>
      reads((watch) =>
        T.ZonedDateTime.from("2024-01-01T00:00[UTC]").with(
          watch("bag", { ...DATE_BAG, timeZone: undefined, calendar: undefined }),
          watch("options", { disambiguation: "reject", offset: "reject", overflow: "reject" }),
        ),
      ),
    () =>
      reads((watch) =>
        new T.PlainDate(2024, 1, 1).toZonedDateTime(
          watch("item", { timeZone: "UTC", plainTime: "10:00" }),
        ),
      ),
    () =>
      reads((watch) =>
        T.PlainYearMonth.from("2024-01").toPlainDate(watch("item", { day: 5, year: 2020 })),
      ),
    () =>
      reads((watch) =>
        T.PlainMonthDay.from("01-05").toPlainDate(watch("item", { day: 9, year: 2020 })),
      ),
    () =>
      reads((watch) =>
        new T.PlainTime(1).with(
          watch("bag", { ...DATE_BAG }),
          watch("options", { overflow: "reject" }),
        ),
      ),
    () => reads((watch) => new T.Duration(1).with(watch("bag", { days: 4 }))),
    () =>
      reads((watch) =>
        T.ZonedDateTime.from("2024-01-01T00:00[UTC]").getTimeZoneTransition(
          watch("options", { direction: "next" }),
        ),
      ),
  ]),
);

export const badOptions = query(() =>
  each([
    () => T.PlainDate.from("2024-01-01", { overflow: "nope" }),
    () => T.PlainDate.from("x", { overflow: "nope" }),
    () => T.PlainDate.from("2024-01-01", null),
    () => T.PlainDate.from({ year: 2024, month: 1, day: 1 }, "reject"),
    () => T.ZonedDateTime.from("2024-01-01T00:00[UTC]", { disambiguation: "x" }),
    () => T.ZonedDateTime.from("2024-01-01T00:00[UTC]", { offset: "x" }),
    () => T.ZonedDateTime.from("x[UTC]", { offset: "x" }),
    () => new T.PlainDate(2024, 1, 1).until("2025-01-01", { largestUnit: "nanoseconds" }),
    () =>
      new T.PlainDate(2024, 1, 1).until("2025-01-01", { smallestUnit: "year", largestUnit: "day" }),
    () => new T.PlainDate(2024, 1, 1).until("2025-01-01", { roundingIncrement: 1e10 }),
    () => new T.PlainDate(2024, 1, 1).until("2025-01-01", { roundingIncrement: NaN }),
    () =>
      new T.PlainDate(2024, 1, 1).until("2025-01-01", {
        roundingIncrement: 3,
        smallestUnit: "day",
      }),
    () => new T.PlainTime(1).until("02:00", { roundingIncrement: 7, smallestUnit: "minute" }),
    () => new T.PlainTime(1).until("02:00", { roundingIncrement: 60, smallestUnit: "minute" }),
    () =>
      T.Instant.from("2024-01-01T00:00Z").round({
        smallestUnit: "minute",
        roundingIncrement: 1440,
      }),
    () =>
      T.Instant.from("2024-01-01T00:00Z").round({ smallestUnit: "minute", roundingIncrement: 7 }),
    () => T.Instant.from("2024-01-01T00:00Z").round({ smallestUnit: "year" }),
    () => T.Instant.from("2024-01-01T00:00Z").round({ smallestUnit: "minutes" }),
    () => T.Instant.from("2024-01-01T00:00Z").toString({ fractionalSecondDigits: -1 }),
    () => T.Instant.from("2024-01-01T00:00Z").toString({ fractionalSecondDigits: 9.9 }),
    () => T.Instant.from("2024-01-01T00:00Z").toString({ fractionalSecondDigits: Infinity }),
    () => T.Instant.from("2024-01-01T00:00Z").toString({ fractionalSecondDigits: "3" }),
    () => T.Instant.from("2024-01-01T00:00Z").toString({ roundingMode: "up" }),
    () => T.Instant.from("2024-01-01T00:00Z").toString({ smallestUnit: "auto" }),
    () => T.Duration.from("PT1H").round({ largestUnit: "hour", smallestUnit: "day" }),
    () => T.Duration.from("PT1H").round({ smallestUnit: "hour", roundingIncrement: 5 }),
    () => T.Duration.from("P1Y").round({ smallestUnit: "hour" }),
    () => T.Duration.from("P1Y").total({ unit: "hour" }),
    () => T.Duration.from("P1Y").total({ unit: "hour", relativeTo: "2024-01-01T00:00[UTC]" }),
    () =>
      T.Duration.from("P1Y").total({
        unit: "hour",
        relativeTo: { year: 2024, month: 1, day: 1, timeZone: "UTC" },
      }),
    () => T.Duration.from("P1Y").total({ unit: "hour", relativeTo: { year: 2024, month: 1 } }),
    () => T.Duration.from("P1Y").total({ unit: "hour", relativeTo: "2024-01-01T00:00Z" }),
    () =>
      T.Duration.from("P1Y").total({
        unit: "hour",
        relativeTo: new T.PlainDateTime(2024, 1, 1, 12),
      }),
    () => T.Duration.from("P1Y").total({ unit: "hour", relativeTo: "bad" }),
  ]),
);

export const methodNames = query(() =>
  each([
    () => new T.PlainTime(1).round({ smallestUnit: "minute", roundingMode: "x" }),
    () =>
      T.ZonedDateTime.from("2024-01-01T00:00[UTC]").round({
        smallestUnit: "minute",
        roundingMode: "x",
      }),
    () => new T.PlainDateTime(2024, 1, 1).round({ smallestUnit: "minute", roundingMode: "x" }),
    () => T.Instant.from("2024-01-01T00:00Z").round({ smallestUnit: "minute", roundingMode: "x" }),
    () => T.Duration.from("PT1H").round({ smallestUnit: "minute", roundingMode: "x" }),
    () => T.PlainMonthDay.from("01-01").with({ day: 2 }, { overflow: "x" }),
    () => T.PlainYearMonth.from("2024-01").with({ month: 2 }, { overflow: "x" }),
    () => new T.PlainDateTime(2024, 1, 1).toString({ calendarName: "x" }),
    () => new T.PlainDateTime(2024, 1, 1).toString({ roundingMode: "x" }),
    () =>
      T.ZonedDateTime.from("2024-01-01T00:00[UTC]").until("2024-01-02T00:00[UTC]", {
        roundingMode: "x",
      }),
    () =>
      T.ZonedDateTime.from("2024-01-01T00:00[UTC]").since("2024-01-02T00:00[UTC]", {
        roundingMode: "x",
      }),
    () => T.Instant.from("2024-01-01T00:00Z").until("2024-01-02T00:00Z", { roundingMode: "x" }),
    () => new T.PlainDate(2024, 1, 1).toPlainDateTime({ hour: 1 }),
    () => new T.PlainDate(2024, 1, 1).toPlainDateTime({}),
    () => new T.PlainDate(2024, 1, 1).toPlainDateTime(5),
    () => new T.PlainDate(2024, 1, 1).toZonedDateTime({ timeZone: "UTC", plainTime: { hour: 30 } }),
    () => T.ZonedDateTime.from("2024-01-01T00:00[UTC]").withPlainTime({ minute: 61 }),
    () =>
      T.PlainDate.from("2024-01-01", {
        get overflow() {
          throw new Error("read");
        },
      }),
    () =>
      T.PlainDate.from("x", {
        get overflow() {
          throw new Error("read");
        },
      }),
    () =>
      T.PlainDate.from(new T.PlainDate(2024, 1, 1), {
        get overflow() {
          throw new Error("read");
        },
      }),
    () =>
      T.ZonedDateTime.from("2024-01-01T00:00[UTC]", {
        get offset() {
          throw new Error("read");
        },
      }),
    () =>
      T.Duration.compare("PT1H", "PT1H", {
        get relativeTo() {
          throw new Error("read");
        },
      }),
    () => T.Duration.compare("PT1H", "PT1H", {}),
  ]),
);
