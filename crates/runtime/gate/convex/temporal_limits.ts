// docs/spec/runtime/globals.yaml, Temporal; docs/spec/runtime/engine.yaml, Gate
import { each, query } from "./lib.ts";

const T = (globalThis as unknown as { Temporal: Record<string, any> }).Temporal;

const str = (value: unknown) => String(value);

export const limits = query(() =>
  each([
    () => str(T.PlainDate.from("-271821-04-19")),
    () => str(T.PlainDate.from("-271821-04-18")),
    () => str(T.PlainDate.from("+275760-09-13")),
    () => str(T.PlainDate.from("+275760-09-14")),
    () => str(T.PlainDateTime.from("-271821-04-19T00:00")),
    () => str(T.PlainDateTime.from("-271821-04-19T00:00:00.000000001")),
    () => str(T.PlainDateTime.from("+275760-09-13T23:59:59.999999999")),
    () => str(T.PlainDateTime.from("+275760-09-13T00:00").add({ days: 1 })),
    () => str(T.PlainDate.from("+275760-09-13").add({ days: 1 })),
    () => str(T.PlainDate.from("-271821-04-19").subtract({ days: 1 })),
    () => str(T.PlainYearMonth.from("-271821-04")),
    () => str(T.PlainYearMonth.from("-271821-03")),
    () => str(T.PlainYearMonth.from("+275760-09")),
    () => str(T.PlainYearMonth.from("+275760-10")),
    () => str(T.Instant.from("-271821-04-20T00:00Z")),
    () => str(T.Instant.from("-271821-04-19T23:59:59.999999999Z")),
    () => str(T.Instant.from("+275760-09-13T00:00Z")),
    () => str(T.Instant.from("+275760-09-13T00:00:00.000000001Z")),
    () => str(T.Instant.from("+275760-09-13T00:00Z").toZonedDateTimeISO("-01:00")),
    () => str(T.Instant.from("+275760-09-13T00:00Z").toZonedDateTimeISO("+01:00")),
    () => str(T.Instant.from("2020-01-01T00:00Z").add({ hours: 2e15 })),
    () => str(T.Instant.from("2020-01-01T00:00Z").add({ nanoseconds: 8.64e21 })),
    () => str(new T.Duration(2 ** 32 - 1)),
    () => str(new T.Duration(0, 0, 0, 0, 0, 0, 2 ** 53 - 1)),
    () => str(new T.Duration(0, 0, 0, 0, 0, 0, 2 ** 53)),
    () => str(new T.Duration(0, 0, 0, 104249991374)),
    () => str(new T.Duration(0, 0, 0, 104249991375)),
    () => str(T.Duration.from({ milliseconds: 9007199254740991 })),
    () => str(T.Duration.from({ microseconds: 9007199254740991 })),
    () => T.Duration.from({ microseconds: 9007199254740991 }).microseconds,
    () => T.Duration.from({ nanoseconds: Number.MAX_SAFE_INTEGER }).total("seconds"),
    () => str(T.Duration.from({ seconds: Number.MAX_SAFE_INTEGER }).add({ seconds: 1 })),
    () => str(T.Duration.from({ hours: 1e12 }).round({ largestUnit: "day" })),
    () =>
      str(
        T.Duration.from({ years: 1, days: 400 }).round({
          largestUnit: "year",
          relativeTo: "2020-02-29",
        }),
      ),
    () =>
      str(T.Duration.from({ months: 1 }).round({ smallestUnit: "day", relativeTo: "2020-01-31" })),
    () =>
      str(T.Duration.from({ weeks: 6 }).round({ largestUnit: "month", relativeTo: "2020-01-31" })),
    () => T.Duration.from({ weeks: 6 }).total({ unit: "week", relativeTo: "2020-01-31" }),
    () =>
      T.Duration.from({ hours: 23 }).total({
        unit: "day",
        relativeTo: "2024-03-10T00:00[America/New_York]",
      }),
    () =>
      T.Duration.from({ hours: 25 }).total({
        unit: "day",
        relativeTo: "2024-11-03T00:00[America/New_York]",
      }),
    () =>
      str(
        T.Duration.from({ hours: 24 }).round({
          largestUnit: "day",
          relativeTo: "2024-03-10T00:00[America/New_York]",
        }),
      ),
    () =>
      str(
        T.Duration.from({ days: 1 }).round({
          largestUnit: "hour",
          relativeTo: "2024-03-10T00:00[America/New_York]",
        }),
      ),
    () =>
      T.Duration.compare(
        { days: 1 },
        { hours: 24 },
        { relativeTo: "2024-03-10T00:00[America/New_York]" },
      ),
    () =>
      T.Duration.compare(
        { days: 1 },
        { hours: 23 },
        { relativeTo: "2024-03-10T00:00[America/New_York]" },
      ),
    () =>
      str(
        T.ZonedDateTime.from("2024-03-10T00:00[America/New_York]").until(
          "2025-03-10T00:00[America/New_York]",
          { largestUnit: "year", smallestUnit: "hour" },
        ),
      ),
    () =>
      str(T.ZonedDateTime.from("2024-01-31T00:00[America/New_York]").add({ months: 1, hours: 1 })),
    () =>
      str(
        T.ZonedDateTime.from("2024-01-31T00:00[America/New_York]").add(
          { months: 1 },
          { overflow: "reject" },
        ),
      ),
    () =>
      str(
        T.ZonedDateTime.from("2024-03-10T00:00[America/New_York]").round({
          smallestUnit: "hour",
          roundingIncrement: 3,
        }),
      ),
    () =>
      str(
        T.ZonedDateTime.from("2024-03-10T11:59:59.999[America/New_York]").round({
          smallestUnit: "day",
          roundingMode: "halfExpand",
        }),
      ),
    () =>
      str(
        T.ZonedDateTime.from("2024-03-10T12:00[America/New_York]").round({
          smallestUnit: "day",
          roundingMode: "halfExpand",
        }),
      ),
    () =>
      str(
        T.PlainDateTime.from("2024-12-31T23:59:59.999999999").round({
          smallestUnit: "microsecond",
        }),
      ),
    () =>
      str(
        T.PlainTime.from("23:59:59.999999999").round({
          smallestUnit: "second",
          roundingMode: "halfEven",
        }),
      ),
    () =>
      str(
        T.PlainTime.from("12:00:00.5").round({ smallestUnit: "second", roundingMode: "halfEven" }),
      ),
    () =>
      str(
        T.PlainTime.from("12:00:01.5").round({ smallestUnit: "second", roundingMode: "halfEven" }),
      ),
    () =>
      [
        "ceil",
        "floor",
        "expand",
        "trunc",
        "halfCeil",
        "halfFloor",
        "halfExpand",
        "halfTrunc",
        "halfEven",
      ].map((roundingMode) => [
        str(T.Duration.from("-PT1.5S").round({ smallestUnit: "second", roundingMode })),
        str(T.Duration.from("PT2.5S").round({ smallestUnit: "second", roundingMode })),
        T.Instant.from("2024-01-01T00:00:00.5Z").toString({ smallestUnit: "second", roundingMode }),
        T.Instant.from("1969-12-31T23:59:59.5Z").toString({ smallestUnit: "second", roundingMode }),
      ]),
  ]),
);

export const coercion = query(() =>
  each([
    () => str(T.PlainDate.from({ year: { valueOf: () => 2020 }, month: "2", day: 3n })),
    () => str(T.PlainDate.from({ year: Symbol("y"), month: 1, day: 1 })),
    () => str(T.PlainDate.from({ year: null, month: 1, day: 1 })),
    () => str(T.PlainDate.from({ year: true, month: 1, day: 1 })),
    () => str(T.PlainDate.from({ year: "", month: 1, day: 1 })),
    () => str(T.PlainDate.from({ year: "abc", month: 1, day: 1 })),
    () =>
      str(T.PlainDate.from({ year: 2020, month: 1, day: 1, monthCode: { toString: () => "M01" } })),
    () => str(T.PlainDate.from({ year: 2020, month: 1, day: 1, monthCode: { toString: () => 1 } })),
    () =>
      str(
        T.PlainDate.from({
          get year(): number {
            throw new Error("boom");
          },
          month: 1,
          day: 1,
        }),
      ),
    () =>
      str(
        T.PlainDate.from({ year: 2020, month: 1, day: 1, calendar: { toString: () => "gregory" } }),
      ),
    () =>
      str(
        T.PlainDate.from({
          year: 2020,
          month: 1,
          day: 1,
          calendar: new T.PlainDate(2020, 1, 1, "japanese"),
        }),
      ),
    () =>
      str(
        T.PlainDate.from({
          year: 2020,
          month: 1,
          day: 1,
          calendar: T.ZonedDateTime.from("2020-01-01T00:00[UTC][u-ca=roc]"),
        }),
      ),
    () => str(T.PlainDate.from({ year: 2020, month: 1, day: 1, calendar: new T.PlainTime() })),
    () => str(new T.PlainDate(2020, 1, 1).until({ year: 2021, month: 1, day: 1 })),
    () => str(new T.PlainDate(2020, 1, 1).until(new T.PlainDateTime(2021, 1, 1, 23))),
    () => str(new T.PlainTime(1).until(new T.PlainDateTime(2021, 1, 1, 23))),
    () => str(new T.PlainTime(1).until(T.ZonedDateTime.from("2020-01-01T05:00[UTC]"))),
    () =>
      str(T.Instant.from("2020-01-01T00:00Z").until(T.ZonedDateTime.from("2020-01-01T05:00[UTC]"))),
    () => str(T.Instant.from({ toString: () => 5 })),
    () => str(T.Instant.from({ [Symbol.toPrimitive]: () => "2020-01-01T00:00Z" })),
    () => str(T.Duration.from({ days: { valueOf: () => 2 } })),
    () => str(T.Duration.from({ days: "1e3" })),
    () => str(T.Duration.from({ days: -0 })),
    () => str(new T.PlainTime(-0, -0.5)),
    () => str(new T.Duration(-0)),
    () => Object.is(new T.Duration(-0).years, -0),
    () =>
      str(
        T.ZonedDateTime.from({
          year: 2020,
          month: 1,
          day: 1,
          timeZone: T.ZonedDateTime.from("2020-01-01T00:00[Asia/Tokyo]"),
        }),
      ),
    () =>
      str(
        T.ZonedDateTime.from({ year: 2020, month: 1, day: 1, timeZone: { toString: () => "UTC" } }),
      ),
    () =>
      str(
        T.Instant.from("2020-01-01T00:00Z").toZonedDateTimeISO(
          T.ZonedDateTime.from("2020-01-01T00:00[+03:00]"),
        ),
      ),
  ]),
);
