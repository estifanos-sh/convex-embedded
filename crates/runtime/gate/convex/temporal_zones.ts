// docs/spec/runtime/globals.yaml, Temporal; docs/spec/runtime/intl.yaml, Data; docs/spec/runtime/engine.yaml, Gate
import { each, query } from "./lib.ts";

const T = (globalThis as unknown as { Temporal: Record<string, any> }).Temporal;

const str = (value: unknown) => String(value);

const CASES: Array<[string, string]> = [
  ["Europe/Berlin", "2024-03-31T02:30"],
  ["Europe/Berlin", "2024-10-27T02:30"],
  ["Australia/Sydney", "2024-10-06T02:30"],
  ["Australia/Sydney", "2024-04-07T02:30"],
  ["America/Santiago", "2024-09-08T00:00"],
  ["America/Santiago", "2024-04-06T23:30"],
  ["America/Havana", "2024-03-10T00:30"],
  ["Pacific/Apia", "2011-12-30T12:00"],
  ["America/St_Johns", "2024-03-10T02:15"],
  ["Asia/Tehran", "2021-03-22T00:30"],
  ["Europe/Dublin", "2024-03-31T01:30"],
  ["Africa/Cairo", "2024-04-26T00:30"],
  ["America/Godthab", "2023-03-25T22:30"],
  ["Europe/Paris", "1900-01-01T00:00"],
  ["America/New_York", "1800-01-01T00:00"],
  ["Asia/Singapore", "1981-12-31T23:45"],
];

export const ambiguity = query(() =>
  each(
    CASES.flatMap(([zone, local]) =>
      ["compatible", "earlier", "later", "reject"].map(
        (disambiguation) => () =>
          str(T.PlainDateTime.from(local).toZonedDateTime(zone, { disambiguation })),
      ),
    ),
  ),
);

export const days = query(() =>
  each(
    CASES.flatMap(([zone, local]) => [
      () => {
        const z = T.PlainDateTime.from(local).toZonedDateTime(zone);
        return [
          z.hoursInDay,
          z.offset,
          z.offsetNanoseconds,
          str(z.startOfDay()),
          str(z.round({ smallestUnit: "day" })),
          str(z.add({ days: 1 })),
          str(z.add({ hours: 24 })),
          str(z.with({ hour: 12 })),
          str(z.getTimeZoneTransition("next")),
          str(z.getTimeZoneTransition("previous")),
        ];
      },
      () => {
        const z = T.PlainDateTime.from(local).toZonedDateTime(zone);
        const later = z.add({ days: 2, hours: 3 });
        return [
          str(z.until(later)),
          str(z.until(later, { largestUnit: "day" })),
          str(z.until(later, { largestUnit: "hour" })),
          str(
            z.until(later, {
              largestUnit: "month",
              smallestUnit: "day",
              roundingMode: "halfExpand",
            }),
          ),
          str(later.since(z, { largestUnit: "year" })),
        ];
      },
    ]),
  ),
);

export const offsets = query(() =>
  each([
    () => str(T.ZonedDateTime.from("1900-01-01T00:00+00:09:21[Europe/Paris]")),
    () => str(T.ZonedDateTime.from("1900-01-01T00:00+00:09[Europe/Paris]")),
    () => str(T.ZonedDateTime.from("1900-01-01T00:00+00:09[Europe/Paris]", { offset: "reject" })),
    () => T.ZonedDateTime.from("1900-01-01T00:00[Europe/Paris]").offset,
    () => T.ZonedDateTime.from("1900-01-01T00:00[Europe/Paris]").toString(),
    () => str(T.ZonedDateTime.from("2024-01-01T00:00+01:00[+01:00]")),
    () => str(T.ZonedDateTime.from("2024-01-01T00:00[+01:30:00]")),
    () => str(T.ZonedDateTime.from("2024-01-01T00:00[+01:30:01]")),
    () => str(T.ZonedDateTime.from("2024-01-01T00:00[-00:00]")),
    () => str(T.ZonedDateTime.from("2024-01-01T00:00[+2400]")),
    () => str(T.Instant.from("2024-01-01T00:00:00+23:59").toZonedDateTimeISO("+23:59")),
    () => str(T.Instant.from("2024-01-01T00:00:00Z").toZonedDateTimeISO("-23:59")),
    () => str(T.Instant.from("2024-01-01T00:00:00Z").toZonedDateTimeISO("+24:00")),
    () => str(T.Instant.from("2024-01-01T00:00:00Z").toZonedDateTimeISO("Etc/GMT-14")),
    () => str(T.Instant.from("2024-01-01T00:00:00Z").toZonedDateTimeISO("Etc/UTC")),
    () => str(T.Instant.from("2024-01-01T00:00:00Z").toZonedDateTimeISO("GMT")),
    () => str(T.Instant.from("2024-01-01T00:00:00Z").toZonedDateTimeISO("Z")),
    () => str(T.Instant.from("2024-01-01T00:00:00Z").toZonedDateTimeISO("2024-01-01T00:00Z")),
    () => str(T.Instant.from("2024-01-01T00:00:00Z").toZonedDateTimeISO("2024-01-01T00:00+05:00")),
    () => str(T.Instant.from("2024-01-01T00:00:00Z").toZonedDateTimeISO("2024-01-01T00:00")),
    () => str(T.Instant.from("2024-01-01T00:00:00Z").toZonedDateTimeISO("Europe/Kyiv")),
    () => str(T.Instant.from("2024-01-01T00:00:00Z").toZonedDateTimeISO("Europe/Kiev")),
    () => str(T.Instant.from("2024-01-01T00:00:00Z").toZonedDateTimeISO("Asia/Saigon")),
    () => str(T.Instant.from("2024-01-01T00:00:00Z").toZonedDateTimeISO("Antarctica/Troll")),
    () => str(T.Instant.from("2024-07-01T00:00:00Z").toZonedDateTimeISO("Antarctica/Troll")),
    () => str(T.Instant.from("2024-01-01T00:00:00Z").toZonedDateTimeISO("America/Ciudad_Juarez")),
    () => str(T.Instant.from("2024-01-01T00:00:00Z").toZonedDateTimeISO("Pacific/Kanton")),
    () => str(T.Instant.from("2024-01-01T00:00:00Z").toZonedDateTimeISO("America/Asuncion")),
    () => str(T.Instant.from("2025-06-01T00:00:00Z").toZonedDateTimeISO("America/Asuncion")),
    () => str(T.Instant.from("2024-01-01T00:00:00Z").toZonedDateTimeISO("Asia/Almaty")),
    () => str(T.Instant.from("2024-06-01T00:00:00Z").toZonedDateTimeISO("Asia/Almaty")),
    () => str(T.Instant.from("2024-01-01T00:00:00Z").toZonedDateTimeISO("SystemV/AST4")),
    () => str(T.Instant.from("2024-01-01T00:00:00Z").toZonedDateTimeISO("CET")),
    () => str(T.Instant.from("2024-01-01T00:00:00Z").toZonedDateTimeISO("PST8PDT")),
    () => str(T.Instant.from("2040-07-01T00:00:00Z").toZonedDateTimeISO("America/New_York")),
    () => str(T.Instant.from("+100000-07-01T00:00:00Z").toZonedDateTimeISO("Europe/London")),
    () => str(T.Instant.from("-100000-07-01T00:00:00Z").toZonedDateTimeISO("Europe/London")),
    () =>
      str(T.ZonedDateTime.from("2024-06-01T00:00[America/New_York]").withTimeZone("Europe/London")),
  ]),
);

export const parsing = query(() =>
  each([
    () => str(T.ZonedDateTime.from("2024-06-01T00:00[!America/New_York]")),
    () => str(T.ZonedDateTime.from("2024-06-01T00:00[America/New_York][!u-ca=hebrew]")),
    () =>
      str(T.ZonedDateTime.from("2024-06-01T00:00[America/New_York][u-ca=hebrew][u-ca=japanese]")),
    () =>
      str(T.ZonedDateTime.from("2024-06-01T00:00[America/New_York][!u-ca=hebrew][u-ca=japanese]")),
    () => str(T.ZonedDateTime.from("2024-06-01T00:00[America/New_York][foo=bar]")),
    () => str(T.ZonedDateTime.from("2024-06-01T00:00[America/New_York][!foo=bar]")),
    () => str(T.ZonedDateTime.from("2024-06-01t00:00[america/new_york]")),
    () => str(T.ZonedDateTime.from("2024-06-01 00:00[UTC]")),
    () => str(T.ZonedDateTime.from("2024-06-01T00:00:00,5[UTC]")),
    () => str(T.ZonedDateTime.from("2024-06-01T23:59:60[UTC]")),
    () => str(T.ZonedDateTime.from("2024-06-01T00:00:00.1234567891[UTC]")),
    () => str(T.ZonedDateTime.from("20240601T000000Z[UTC]")),
    () => str(T.ZonedDateTime.from("2024-06-01T00:00[UTC][UTC]")),
    () => str(T.ZonedDateTime.from("2024-06-01T00:00−05:00[America/New_York]")),
    () => str(T.Instant.from("2024-06-01T24:00Z")),
    () => str(T.Instant.from("2024-06-01T00:00:00.000000000000Z")),
    () => str(T.PlainDate.from("2024-06-01[u-ca=iso8601][u-ca=iso8601]")),
    () => str(T.PlainTime.from("T00")),
    () => str(T.PlainTime.from("00")),
    () => str(T.PlainTime.from("0000")),
    () => str(T.PlainTime.from("1200")),
    () => str(T.PlainTime.from("12-00")),
    () => str(T.PlainYearMonth.from("202406")),
    () => str(T.PlainYearMonth.from("2024-06[u-ca=gregory]")),
    () => str(T.PlainMonthDay.from("0601")),
    () => str(T.PlainMonthDay.from("06-01[u-ca=gregory]")),
    () => str(T.Duration.from("P1Y1M1W1DT1H1M1.1S")),
    () => str(T.Duration.from("p1d")),
    () => str(T.Duration.from("PT1,5S")),
    () => str(T.Duration.from("P1.5D")),
    () => str(T.Duration.from("PT1.5H1M")),
    () => str(T.Duration.from("+P1D")),
    () => str(T.Duration.from("−P1D")),
    () => str(T.Duration.from("PT0.0000000001S")),
  ]),
);
