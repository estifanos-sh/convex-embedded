// `Temporal`, answered as Convex's V8 answers it (`temporal_rs` behind V8's object model).
import { each, query } from "./lib.ts";

const T = (globalThis as unknown as { Temporal: Record<string, any> }).Temporal;

const str = (value: unknown) => String(value);
const get = (proto: object, name: string, self: unknown) => {
  const getter: unknown = Reflect.get(Object.getOwnPropertyDescriptor(proto, name) ?? {}, "get");
  return typeof getter === "function" ? Reflect.apply(getter, self, []) : "no getter";
};
const date = (ms: number): any => new Date(ms);
const fields = (value: any, names: string[]) => names.map((name) => value[name]);
const DATE_FIELDS = [
  "calendarId",
  "era",
  "eraYear",
  "year",
  "month",
  "monthCode",
  "day",
  "dayOfWeek",
  "dayOfYear",
  "weekOfYear",
  "yearOfWeek",
  "daysInWeek",
  "daysInMonth",
  "daysInYear",
  "monthsInYear",
  "inLeapYear",
];
const TIME_FIELDS = ["hour", "minute", "second", "millisecond", "microsecond", "nanosecond"];
const DURATION_FIELDS = [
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
];

export const shape = query(() =>
  each([
    () => Object.prototype.toString.call(T),
    () => Object.getOwnPropertyNames(T),
    () => Object.getOwnPropertyDescriptor(globalThis, "Temporal") !== undefined,
    () => {
      const d = Object.getOwnPropertyDescriptor(globalThis, "Temporal");
      return [d?.writable, d?.enumerable, d?.configurable];
    },
    ...[
      "PlainDate",
      "PlainTime",
      "PlainDateTime",
      "ZonedDateTime",
      "Duration",
      "Instant",
      "PlainYearMonth",
      "PlainMonthDay",
    ].flatMap((name) => [
      () => [T[name].name, T[name].length, Object.getOwnPropertyNames(T[name])],
      () => Object.getOwnPropertyNames(T[name].prototype),
      () => Object.prototype.toString.call(T[name].prototype),
      () =>
        Object.getOwnPropertyNames(T[name].prototype).map((key) => {
          const d = Object.getOwnPropertyDescriptor(T[name].prototype, key);
          return [
            key,
            typeof d?.get,
            d?.get?.name,
            typeof d?.value === "function" ? d.value.length : "-",
            d?.enumerable,
          ];
        }),
      () => T[name](),
      () => T[name].prototype.toString.call({}),
    ]),
  ]),
);

export const now = query(() => {
  const now = T.Instant.fromEpochMilliseconds(Date.now());
  const checks: unknown[] = [
    T.Now.instant().epochNanoseconds === now.epochNanoseconds,
    T.Now.timeZoneId(),
    Object.keys(T.Now),
    Object.getOwnPropertyNames(T.Now),
    Object.prototype.toString.call(T.Now),
    Object.getOwnPropertyNames(T.Now).map((key) => [key, T.Now[key].name, T.Now[key].length]),
  ];
  for (const timeZone of [undefined, "UTC", "America/Los_Angeles", "+05:30"]) {
    const expected = now.toZonedDateTimeISO(timeZone ?? "UTC");
    checks.push(
      T.Now.zonedDateTimeISO(timeZone).toString() === expected.toString(),
      T.Now.plainDateTimeISO(timeZone).toString() === expected.toPlainDateTime().toString(),
      T.Now.plainDateISO(timeZone).toString() === expected.toPlainDate().toString(),
      T.Now.plainTimeISO(timeZone).toString() === expected.toPlainTime().toString(),
    );
  }
  for (const name of ["zonedDateTimeISO", "plainDateTimeISO", "plainDateISO", "plainTimeISO"]) {
    const method = T.Now[name];
    checks.push(method().toString() === method("UTC").toString());
    for (const bad of ["invalid time zone", null, 5]) {
      try {
        method(bad);
        checks.push("no throw");
      } catch (error) {
        checks.push(`${(error as Error).name}: ${(error as Error).message}`);
      }
    }
  }
  return checks;
});

export const plainDate = query(() =>
  each([
    () => fields(new T.PlainDate(2024, 2, 29), DATE_FIELDS),
    () => fields(new T.PlainDate(2023, 12, 31), DATE_FIELDS),
    () => fields(new T.PlainDate(2021, 1, 1), DATE_FIELDS),
    () => str(new T.PlainDate(2024, 1, 1)),
    () => str(new T.PlainDate(-1, 1, 1)),
    () => str(new T.PlainDate(275760, 9, 13)),
    () => str(new T.PlainDate(275760, 9, 14)),
    () => str(new T.PlainDate(-271821, 4, 19)),
    () => str(new T.PlainDate(2024, 13, 1)),
    () => str(new T.PlainDate(2023, 2, 29)),
    () => str(new T.PlainDate(2024, 0, 1)),
    () => str(new T.PlainDate("2024", "1", "5")),
    () => str(new T.PlainDate(2024.9, 1.9, 5.9)),
    () => str(new T.PlainDate(Infinity, 1, 1)),
    () => str(new T.PlainDate(NaN, 1, 1)),
    () => str(new T.PlainDate()),
    () => str(new T.PlainDate(2024, 1, 1, "gregory")),
    () => str(new T.PlainDate(2024, 1, 1, "GREGORY")),
    () => str(new T.PlainDate(2024, 1, 1, "bogus")),
    () => str(new T.PlainDate(2024, 1, 1, 5)),
    () => str(new T.PlainDate(2024, 1, 1, "islamic-rgsa")),
    () => str(new T.PlainDate(1e10, 1, 1)),
  ]),
);

export const plainDateFrom = query(() =>
  each([
    () => str(T.PlainDate.from("2024-03-15")),
    () => str(T.PlainDate.from("2024-03-15T10:20:30")),
    () => str(T.PlainDate.from("2024-03-15T10:20:30+05:00[Asia/Kolkata]")),
    () => str(T.PlainDate.from("2024-03-15[u-ca=hebrew]")),
    () => str(T.PlainDate.from("20240315")),
    () => str(T.PlainDate.from("+002024-03-15")),
    () => str(T.PlainDate.from("-000001-03-15")),
    () => str(T.PlainDate.from("-000000-03-15")),
    () => str(T.PlainDate.from("2024-02-30")),
    () => str(T.PlainDate.from("2024-03-15Z")),
    () => str(T.PlainDate.from("x")),
    () => str(T.PlainDate.from("")),
    () => str(T.PlainDate.from({ year: 2024, month: 2, day: 31 })),
    () => str(T.PlainDate.from({ year: 2024, month: 2, day: 31 }, { overflow: "reject" })),
    () => str(T.PlainDate.from({ year: 2024, month: 2, day: 31 }, { overflow: "bad" })),
    () => str(T.PlainDate.from({ year: 2024, month: 2, day: 31 }, 5)),
    () => str(T.PlainDate.from({ year: 2024, monthCode: "M02", day: 3 })),
    () => str(T.PlainDate.from({ year: 2024, monthCode: "M13", day: 3 })),
    () => str(T.PlainDate.from({ year: 2024, monthCode: "X", day: 3 })),
    () => str(T.PlainDate.from({ year: 2024, monthCode: 5, day: 3 })),
    () => str(T.PlainDate.from({ year: 2024, month: 3, monthCode: "M02", day: 3 })),
    () => str(T.PlainDate.from({ year: 2024, day: 3 })),
    () => str(T.PlainDate.from({ year: 2024 })),
    () => str(T.PlainDate.from({ year: 2024, month: 0, day: 1 })),
    () => str(T.PlainDate.from({ year: 2024, month: -1, day: 1 })),
    () => str(T.PlainDate.from({ year: 2024, month: 1, day: 1, calendar: "gregory" })),
    () =>
      str(T.PlainDate.from({ era: "ce", eraYear: 2024, month: 1, day: 1, calendar: "gregory" })),
    () => str(T.PlainDate.from({ era: "bce", eraYear: 5, month: 1, day: 1, calendar: "gregory" })),
    () =>
      str(T.PlainDate.from({ era: "reiwa", eraYear: 6, month: 1, day: 1, calendar: "japanese" })),
    () => str(T.PlainDate.from({ year: 5784, monthCode: "M05L", day: 1, calendar: "hebrew" })),
    () => str(T.PlainDate.from({ year: 5785, monthCode: "M05L", day: 1, calendar: "hebrew" })),
    () => str(T.PlainDate.from({ year: 1445, month: 9, day: 1, calendar: "islamic-umalqura" })),
    () => str(T.PlainDate.from({ year: 2024, month: 1, day: 1, calendar: "x" })),
    () => str(T.PlainDate.from({ year: 2024, month: 1, day: 1, calendar: 5 })),
    () => str(T.PlainDate.from(5)),
    () => str(T.PlainDate.from(null)),
    () => str(T.PlainDate.from(new T.PlainDateTime(2020, 1, 2, 3))),
    () => str(T.PlainDate.from(T.ZonedDateTime.from("2020-01-02T23:00-05:00[America/New_York]"))),
    () => str(T.PlainDate.from({ year: "2024", month: "2", day: "1" })),
    () => str(T.PlainDate.from({ year: 2024.7, month: 2.2, day: 1.9 })),
    () => str(T.PlainDate.from({ year: Infinity, month: 2, day: 1 })),
    () => str(T.PlainDate.from({ year: 2024, month: 2, day: 1e10 }, { overflow: "reject" })),
    () => str(T.PlainDate.from({ year: 2024, month: 2, day: 300 })),
    () => {
      const log: string[] = [];
      const bag = new Proxy(
        { year: 2024, month: 1, day: 1 },
        {
          get(target: any, key) {
            log.push(String(key));
            return target[key];
          },
        },
      );
      T.PlainDate.from(bag);
      return log;
    },
  ]),
);

export const plainDateMath = query(() => {
  const d = new T.PlainDate(2024, 1, 31);
  return each([
    () => str(d.add({ months: 1 })),
    () => str(d.add({ months: 1 }, { overflow: "reject" })),
    () => str(d.add("P1M")),
    () => str(d.add("P1Y2M3W4D")),
    () => str(d.add({ days: -40 })),
    () => str(d.add({ hours: 25 })),
    () => str(d.add({ hours: 24 })),
    () => str(d.subtract({ years: 1, days: 1 })),
    () => str(d.add({})),
    () => str(d.add({ foo: 1 })),
    () => str(d.add(5)),
    () => str(d.add("bad")),
    () => str(d.add({ months: 1.5 })),
    () => str(d.add({ years: 1e10 })),
    () => str(d.until(new T.PlainDate(2025, 3, 1))),
    () => str(d.until(new T.PlainDate(2025, 3, 1), { largestUnit: "year" })),
    () => str(d.until(new T.PlainDate(2025, 3, 1), { largestUnit: "months" })),
    () => str(d.until(new T.PlainDate(2025, 3, 1), { largestUnit: "week" })),
    () => str(d.until(new T.PlainDate(2025, 3, 1), { largestUnit: "hour" })),
    () =>
      str(
        d.until(new T.PlainDate(2025, 3, 1), { smallestUnit: "month", roundingMode: "halfExpand" }),
      ),
    () => str(d.until(new T.PlainDate(2025, 3, 1), { smallestUnit: "year", roundingIncrement: 2 })),
    () => str(d.until("2023-01-01", { largestUnit: "year" })),
    () => str(d.since("2023-01-01", { largestUnit: "year" })),
    () => str(d.since("2023-01-01", { largestUnit: "bogus" })),
    () => str(d.since("2023-01-01", { roundingIncrement: 0 })),
    () => str(d.since("2023-01-01", { roundingMode: "nearest" })),
    () => str(d.since("2023-01-01", 5)),
    () => str(d.since("2023-01-01[u-ca=hebrew]")),
    () => str(d.with({ day: 15 })),
    () => str(d.with({ month: 2 })),
    () => str(d.with({ month: 2 }, { overflow: "reject" })),
    () => str(d.with({ monthCode: "M02", day: 29 })),
    () => str(d.with({ year: 2023, month: 2 })),
    () => str(d.with({})),
    () => str(d.with({ calendar: "gregory" })),
    () => str(d.with({ timeZone: "UTC" })),
    () => str(d.with(new T.PlainDate(2020, 1, 1))),
    () => str(d.with("2020-01-01")),
    () => str(d.withCalendar("japanese")),
    () => fields(d.withCalendar("japanese"), DATE_FIELDS),
    () => fields(d.withCalendar("hebrew"), DATE_FIELDS),
    () => fields(d.withCalendar("chinese"), DATE_FIELDS),
    () => fields(d.withCalendar("islamic-civil"), DATE_FIELDS),
    () => fields(d.withCalendar("buddhist"), DATE_FIELDS),
    () => fields(d.withCalendar("roc"), DATE_FIELDS),
    () => fields(d.withCalendar("persian"), DATE_FIELDS),
    () => fields(d.withCalendar("indian"), DATE_FIELDS),
    () => fields(d.withCalendar("coptic"), DATE_FIELDS),
    () => fields(d.withCalendar("ethiopic"), DATE_FIELDS),
    () => fields(d.withCalendar("ethioaa"), DATE_FIELDS),
    () => fields(d.withCalendar("dangi"), DATE_FIELDS),
    () => fields(d.withCalendar("gregory"), DATE_FIELDS),
    () => str(d.withCalendar("iso8601")),
    () => str(d.withCalendar("2020-01-01[u-ca=japanese]")),
    () => str(d.withCalendar(new T.PlainDate(2020, 1, 1, "roc"))),
    () => str(d.withCalendar("islamic")),
    () => str(d.withCalendar("islamicc")),
    () => str(d.withCalendar(null)),
    () => str(d.withCalendar("unknown")),
    () => [
      d.equals("2024-01-31"),
      d.equals(new T.PlainDate(2024, 1, 31, "gregory")),
      d.equals({ year: 2024, month: 1, day: 31 }),
    ],
    () => [
      T.PlainDate.compare("2024-01-01", "2024-01-02"),
      T.PlainDate.compare("2024-01-02", "2024-01-01"),
      T.PlainDate.compare("2024-01-01", "2024-01-01[u-ca=japanese]"),
    ],
    () => str(d.toPlainDateTime()),
    () => str(d.toPlainDateTime("10:20")),
    () => str(d.toPlainDateTime({ hour: 25 })),
    () => str(d.toPlainYearMonth()),
    () => str(d.toPlainMonthDay()),
    () => str(d.withCalendar("hebrew").toPlainMonthDay()),
    () => str(d.toZonedDateTime("America/New_York")),
    () => str(d.toZonedDateTime({ timeZone: "Asia/Tokyo", plainTime: "12:00" })),
    () => str(d.toZonedDateTime({ timeZone: "Europe/London" })),
    () => str(d.toZonedDateTime(T.ZonedDateTime.from("2020-01-01T00:00[Asia/Kolkata]"))),
    () => str(d.toZonedDateTime("bad/zone")),
    () => str(new T.PlainDate(2024, 3, 10).toZonedDateTime({ timeZone: "America/Santiago" })),
    () => [
      d.toString(),
      d.toString({ calendarName: "always" }),
      d.toString({ calendarName: "never" }),
      d.toString({ calendarName: "critical" }),
    ],
    () => d.withCalendar("gregory").toString({ calendarName: "auto" }),
    () => d.toString({ calendarName: "bad" }),
    () => d.toString(5),
    () => d.toJSON(),
    () => JSON.stringify({ d }),
    () => d.valueOf(),
    () => d + 1,
    () => `${d}`,
  ]);
});

export const plainTime = query(() => {
  const t = new T.PlainTime(13, 45, 30, 123, 456, 789);
  return each([
    () => fields(t, TIME_FIELDS),
    () => str(t),
    () => str(new T.PlainTime()),
    () => str(new T.PlainTime(24)),
    () => str(new T.PlainTime(1, 60)),
    () => str(new T.PlainTime(-1)),
    () => str(new T.PlainTime(1.9, 2.9)),
    () => str(T.PlainTime.from("12:34")),
    () => str(T.PlainTime.from("T12:34:56.789")),
    () => str(T.PlainTime.from("2020-01-01T12:34:56")),
    () => str(T.PlainTime.from("12:34:60")),
    () => str(T.PlainTime.from("25:00")),
    () => str(T.PlainTime.from("12:34Z")),
    () => str(T.PlainTime.from({ hour: 25 })),
    () => str(T.PlainTime.from({ hour: 25 }, { overflow: "reject" })),
    () => str(T.PlainTime.from({ minute: -1 })),
    () => str(T.PlainTime.from({})),
    () => str(T.PlainTime.from({ hours: 1 })),
    () => str(T.PlainTime.from(new T.PlainDateTime(2020, 1, 1, 5, 6))),
    () => str(t.add({ hours: 12 })),
    () => str(t.add({ days: 1, minutes: 30 })),
    () => str(t.subtract("PT14H")),
    () => str(t.with({ hour: 1 })),
    () => str(t.with({ hour: 99 }, { overflow: "reject" })),
    () => str(t.with({})),
    () => str(t.until("15:00")),
    () => str(t.until("15:00", { largestUnit: "minute" })),
    () => str(t.until("15:00", { smallestUnit: "minute", roundingMode: "ceil" })),
    () => str(t.until("15:00", { largestUnit: "day" })),
    () => str(t.since("10:00", { smallestUnit: "hour" })),
    () => str(t.round("hour")),
    () => str(t.round({ smallestUnit: "minute", roundingIncrement: 15 })),
    () => str(t.round({ smallestUnit: "minute", roundingIncrement: 7 })),
    () => str(t.round({ smallestUnit: "second", roundingMode: "floor" })),
    () => str(t.round({ smallestUnit: "day" })),
    () => str(t.round({})),
    () => str(t.round()),
    () => str(t.round(5)),
    () => [t.equals("13:45:30.123456789"), t.equals("13:45")],
    () => [
      T.PlainTime.compare("01:00", "02:00"),
      T.PlainTime.compare("02:00", "01:00"),
      T.PlainTime.compare("01:00", "01:00"),
    ],
    () => [
      t.toString(),
      t.toString({ fractionalSecondDigits: 0 }),
      t.toString({ fractionalSecondDigits: 3 }),
      t.toString({ fractionalSecondDigits: "auto" }),
      t.toString({ smallestUnit: "minute" }),
      t.toString({ smallestUnit: "second", roundingMode: "halfExpand" }),
      t.toString({ smallestUnit: "millisecond" }),
    ],
    () => t.toString({ fractionalSecondDigits: 10 }),
    () => t.toString({ fractionalSecondDigits: "x" }),
    () => t.toString({ smallestUnit: "hour" }),
    () => t.toString({ smallestUnit: "day" }),
    () => t.toJSON(),
    () => t.valueOf(),
  ]);
});

export const plainDateTime = query(() => {
  const dt = new T.PlainDateTime(2024, 3, 10, 2, 30, 15, 500);
  return each([
    () => fields(dt, [...DATE_FIELDS, ...TIME_FIELDS]),
    () => str(dt),
    () => str(new T.PlainDateTime(2024, 1, 1)),
    () => str(new T.PlainDateTime(2024, 1, 1, 24)),
    () => str(new T.PlainDateTime(2024, 2, 30, 1)),
    () => str(new T.PlainDateTime(2024, 1, 1, 0, 0, 0, 0, 0, 0, "japanese")),
    () => str(T.PlainDateTime.from("2024-03-10T02:30")),
    () => str(T.PlainDateTime.from("2024-03-10")),
    () =>
      str(T.PlainDateTime.from("2024-03-10T02:30:00.123456789+01:00[Europe/Paris][u-ca=gregory]")),
    () => str(T.PlainDateTime.from({ year: 2024, month: 3, day: 10, hour: 26 })),
    () =>
      str(
        T.PlainDateTime.from({ year: 2024, month: 3, day: 10, hour: 26 }, { overflow: "reject" }),
      ),
    () => str(T.PlainDateTime.from(new T.PlainDate(2020, 5, 5))),
    () => str(dt.add({ hours: 23, minutes: 30 })),
    () => str(dt.add({ months: 1, nanoseconds: 1 })),
    () => str(dt.subtract({ weeks: 2 })),
    () => str(dt.with({ hour: 5, day: 1 })),
    () => str(dt.withPlainTime()),
    () => str(dt.withPlainTime("12:00")),
    () => str(dt.withCalendar("buddhist")),
    () => str(dt.until("2025-01-01T00:00")),
    () => str(dt.until("2025-01-01T00:00", { largestUnit: "year", smallestUnit: "hour" })),
    () => str(dt.since("2020-02-29T12:00", { largestUnit: "month" })),
    () => str(dt.round("hour")),
    () => str(dt.round({ smallestUnit: "day" })),
    () => str(dt.round({ smallestUnit: "day", roundingMode: "floor" })),
    () => str(dt.round({ smallestUnit: "month" })),
    () => str(dt.toZonedDateTime("America/New_York")),
    () => str(dt.toZonedDateTime("America/New_York", { disambiguation: "earlier" })),
    () => str(dt.toZonedDateTime("America/New_York", { disambiguation: "later" })),
    () => str(dt.toZonedDateTime("America/New_York", { disambiguation: "reject" })),
    () =>
      str(
        new T.PlainDateTime(2024, 11, 3, 1, 30).toZonedDateTime("America/New_York", {
          disambiguation: "later",
        }),
      ),
    () =>
      str(
        new T.PlainDateTime(2024, 11, 3, 1, 30).toZonedDateTime("America/New_York", {
          disambiguation: "reject",
        }),
      ),
    () => [str(dt.toPlainDate()), str(dt.toPlainTime())],
    () => [
      dt.toString(),
      dt.toString({ smallestUnit: "minute" }),
      dt.toString({ fractionalSecondDigits: 6 }),
      dt.toString({ calendarName: "always" }),
      dt.toString({ smallestUnit: "second", roundingMode: "ceil" }),
    ],
    () => dt.toString({ smallestUnit: "hour" }),
    () => dt.toString({ calendarName: "x" }),
    () => [dt.equals("2024-03-10T02:30:15.5"), T.PlainDateTime.compare(dt, "2024-03-10")],
    () => dt.valueOf(),
  ]);
});

const ZONES = [
  "UTC",
  "America/New_York",
  "Europe/London",
  "Asia/Kolkata",
  "Asia/Kathmandu",
  "Australia/Lord_Howe",
  "Pacific/Chatham",
  "America/Sao_Paulo",
  "Africa/Casablanca",
  "+05:30",
  "-08:00",
  "Asia/Calcutta",
  "america/new_york",
  "Etc/GMT+5",
  "EST",
  "US/Pacific",
];

export const zonedDateTime = query(() => {
  const instant = T.Instant.from("2024-03-10T07:30:00Z");
  const z = () => T.ZonedDateTime.from("2024-03-09T02:30[America/New_York]");
  return each([
    ...ZONES.map((zone) => () => {
      const z = instant.toZonedDateTimeISO(zone);
      return [
        str(z),
        z.timeZoneId,
        z.offset,
        z.offsetNanoseconds,
        z.hoursInDay,
        str(z.startOfDay()),
        str(z.getTimeZoneTransition("next")),
        str(z.getTimeZoneTransition("previous")),
      ];
    }),
    () =>
      fields(instant.toZonedDateTimeISO("Asia/Tokyo"), [
        ...DATE_FIELDS,
        ...TIME_FIELDS,
        "epochMilliseconds",
      ]),
    () => typeof instant.toZonedDateTimeISO("UTC").epochNanoseconds,
    () => String(instant.toZonedDateTimeISO("UTC").epochNanoseconds),
    () => str(new T.ZonedDateTime(0n, "UTC")),
    () => str(new T.ZonedDateTime(0n, "Europe/Berlin", "japanese")),
    () => str(new T.ZonedDateTime(0, "UTC")),
    () => str(new T.ZonedDateTime("1", "UTC")),
    () => str(new T.ZonedDateTime(0n, "2020-01-01T00:00[UTC]")),
    () => str(new T.ZonedDateTime(0n, "Mars/Base")),
    () => str(new T.ZonedDateTime(0n, 5)),
    () => str(new T.ZonedDateTime(10n ** 30n, "UTC")),
    () => str(T.ZonedDateTime.from("2024-03-10T02:30[America/New_York]")),
    () =>
      str(
        T.ZonedDateTime.from("2024-03-10T02:30[America/New_York]", { disambiguation: "earlier" }),
      ),
    () =>
      str(T.ZonedDateTime.from("2024-03-10T02:30[America/New_York]", { disambiguation: "reject" })),
    () => str(T.ZonedDateTime.from("2024-11-03T01:30-05:00[America/New_York]")),
    () => str(T.ZonedDateTime.from("2024-11-03T01:30-04:00[America/New_York]")),
    () => str(T.ZonedDateTime.from("2024-11-03T01:30+01:00[America/New_York]")),
    () =>
      str(T.ZonedDateTime.from("2024-11-03T01:30+01:00[America/New_York]", { offset: "ignore" })),
    () => str(T.ZonedDateTime.from("2024-11-03T01:30+01:00[America/New_York]", { offset: "use" })),
    () =>
      str(T.ZonedDateTime.from("2024-11-03T01:30+01:00[America/New_York]", { offset: "prefer" })),
    () => str(T.ZonedDateTime.from("2024-01-01T00:00Z")),
    () => str(T.ZonedDateTime.from("2024-01-01T00:00Z[UTC]")),
    () => str(T.ZonedDateTime.from("2024-01-01T00:00[UTC][u-ca=hebrew]")),
    () =>
      str(
        T.ZonedDateTime.from({
          year: 2024,
          month: 3,
          day: 10,
          hour: 2,
          minute: 30,
          timeZone: "America/New_York",
        }),
      ),
    () => str(T.ZonedDateTime.from({ year: 2024, month: 3, day: 10 })),
    () =>
      str(
        T.ZonedDateTime.from({
          year: 2024,
          month: 3,
          day: 10,
          timeZone: "Asia/Tokyo",
          offset: "+09:00",
        }),
      ),
    () =>
      str(
        T.ZonedDateTime.from({
          year: 2024,
          month: 3,
          day: 10,
          timeZone: "Asia/Tokyo",
          offset: "+08:00",
        }),
      ),
    () =>
      str(
        T.ZonedDateTime.from({
          year: 2024,
          month: 3,
          day: 10,
          timeZone: "Asia/Tokyo",
          offset: "x",
        }),
      ),
    () =>
      str(
        T.ZonedDateTime.from({ year: 2024, month: 3, day: 10, timeZone: "Asia/Tokyo", offset: 9 }),
      ),
    () => str(z().add({ days: 1 })),
    () => str(z().add({ hours: 24 })),
    () => str(z().add({ months: 1 })),
    () => str(z().subtract({ days: 1, hours: 1 })),
    () => str(z().with({ day: 10 })),
    () => str(z().with({ day: 10 }, { disambiguation: "later" })),
    () => str(z().with({ hour: 10, offset: "-05:00" })),
    () => str(z().with({ offset: "+01:00" })),
    () => str(z().withPlainTime("02:30")),
    () => str(z().withPlainTime()),
    () => str(z().withTimeZone("Asia/Tokyo")),
    () => str(z().withCalendar("gregory")),
    () => str(z().round("hour")),
    () => str(z().round({ smallestUnit: "day" })),
    () => str(z().until("2024-03-11T02:30[America/New_York]")),
    () => str(z().until("2024-03-11T02:30[America/New_York]", { largestUnit: "day" })),
    () => str(z().since("2023-01-01T00:00[America/New_York]", { largestUnit: "year" })),
    () => str(z().until("2024-03-11T02:30[Asia/Tokyo]", { largestUnit: "day" })),
    () => z().equals("2024-03-09T02:30-05:00[America/New_York]"),
    () => z().equals("2024-03-09T02:30-05:00[US/Eastern]"),
    () => T.ZonedDateTime.compare(z(), "2024-03-09T07:30Z[UTC]"),
    () => z().toString({ offset: "never" }),
    () => z().toString({ timeZoneName: "never" }),
    () => z().toString({ timeZoneName: "critical" }),
    () => z().toString({ calendarName: "always" }),
    () => z().toString({ smallestUnit: "minute" }),
    () => z().toString({ fractionalSecondDigits: 2 }),
    () => str(z().toInstant()),
    () => str(z().toPlainDate()),
    () => str(z().toPlainTime()),
    () => str(z().toPlainDateTime()),
    () => z().toJSON(),
    () =>
      T.ZonedDateTime.from("2024-03-09T02:30[America/New_York]").toString({ smallestUnit: "hour" }),
    () => T.ZonedDateTime.from("2024-03-09T02:30[America/New_York]").getTimeZoneTransition(),
    () =>
      T.ZonedDateTime.from("2024-03-09T02:30[America/New_York]").getTimeZoneTransition("sideways"),
    () => T.ZonedDateTime.from("2024-03-09T02:30[America/New_York]").getTimeZoneTransition({}),
    () => T.ZonedDateTime.from("2024-03-09T02:30[America/New_York]").getTimeZoneTransition(5),
    () => T.ZonedDateTime.from("2024-03-09T02:30[UTC]").getTimeZoneTransition("next"),
    () => str(T.ZonedDateTime.from("2024-03-09T02:30[America/New_York]").with({})),
    () => str(T.ZonedDateTime.from("2024-03-09T02:30[America/New_York]").with({ timeZone: "UTC" })),
    () => str(T.ZonedDateTime.from("2024-03-09T02:30[America/New_York]").withTimeZone("bad")),
    () => T.ZonedDateTime.from("2024-03-09T02:30[America/New_York]").valueOf(),
  ]);
});

export const instant = query(() => {
  const i = T.Instant.from("2024-01-15T12:34:56.789123456Z");
  return each([
    () => [i.epochMilliseconds, String(i.epochNanoseconds), typeof i.epochNanoseconds],
    () => str(i),
    () => str(new T.Instant(0n)),
    () => str(new T.Instant(-1n)),
    () => str(new T.Instant(8640000000000000000000n)),
    () => str(new T.Instant(8640000000000000000001n)),
    () => str(new T.Instant(0)),
    () => str(new T.Instant("123")),
    () => str(new T.Instant("abc")),
    () => str(new T.Instant(true)),
    () => str(new T.Instant()),
    () => str(T.Instant.fromEpochMilliseconds(1e12)),
    () => str(T.Instant.fromEpochMilliseconds(1.5)),
    () => str(T.Instant.fromEpochMilliseconds(8.64e15)),
    () => str(T.Instant.fromEpochMilliseconds(8.64e15 + 1)),
    () => str(T.Instant.fromEpochMilliseconds("5")),
    () => str(T.Instant.fromEpochNanoseconds(5n)),
    () => str(T.Instant.fromEpochNanoseconds(5)),
    () => str(T.Instant.from("2024-01-15T12:34:56+05:30")),
    () => str(T.Instant.from("2024-01-15T12:34:56")),
    () => str(T.Instant.from("2024-01-15T12:34:56Z[America/New_York]")),
    () => str(T.Instant.from("1970-01-01T00:00:00.000000001Z")),
    () => str(T.Instant.from(T.ZonedDateTime.from("2020-01-01T00:00[Asia/Tokyo]"))),
    () => str(T.Instant.from({ toString: () => "2020-01-01T00:00Z" })),
    () => str(T.Instant.from(5)),
    () => str(i.add({ hours: 1, nanoseconds: 1 })),
    () => str(i.add({ days: 1 })),
    () => str(i.add({ years: 1 })),
    () => str(i.subtract("PT1.5S")),
    () => str(i.until("2024-01-16T00:00Z")),
    () => str(i.until("2024-01-16T00:00Z", { largestUnit: "hour" })),
    () => str(i.until("2024-01-16T00:00Z", { largestUnit: "day" })),
    () => str(i.since("2024-01-01T00:00Z", { smallestUnit: "minute" })),
    () => str(i.round("second")),
    () => str(i.round({ smallestUnit: "minute", roundingIncrement: 30 })),
    () => str(i.round({ smallestUnit: "hour", roundingMode: "trunc" })),
    () => str(i.round({ smallestUnit: "day" })),
    () => str(i.round(5)),
    () => [
      i.toString(),
      i.toString({ timeZone: "Asia/Tokyo" }),
      i.toString({ timeZone: "+01:00" }),
      i.toString({ smallestUnit: "second" }),
      i.toString({ fractionalSecondDigits: 4, roundingMode: "ceil" }),
      i.toString({ smallestUnit: "minute" }),
    ],
    () => i.toString({ smallestUnit: "hour" }),
    () => i.toString({ timeZone: "bad" }),
    () => [
      i.equals(i),
      i.equals("2024-01-15T12:34:56.789123456Z"),
      T.Instant.compare(i, "2025-01-01T00:00Z"),
    ],
    () => str(i.toZonedDateTimeISO("Europe/Paris")),
    () => str(i.toZonedDateTimeISO()),
    () => i.toJSON(),
    () => i.valueOf(),
    () => str(date(0).toTemporalInstant()),
    () => str(date(1700000000123).toTemporalInstant()),
    () => date(NaN).toTemporalInstant(),
    () => [date(0).toTemporalInstant.name, date(0).toTemporalInstant.length],
  ]);
});

export const duration = query(() => {
  const d = new T.Duration(1, 2, 3, 4, 5, 6, 7, 8, 9, 10);
  return each([
    () => fields(d, DURATION_FIELDS),
    () => str(d),
    () => str(new T.Duration()),
    () => fields(new T.Duration(), DURATION_FIELDS),
    () => str(new T.Duration(-1, -2)),
    () => str(new T.Duration(1, -2)),
    () => str(new T.Duration(1.5)),
    () => str(new T.Duration(Infinity)),
    () => str(new T.Duration(2 ** 32)),
    () => str(new T.Duration(0, 0, 0, 0, 0, 0, 0, 0, 0, 1e20)),
    () => str(new T.Duration(0, 0, 0, 0, 0, 0, 0, 0, 0, 9007199254740991)),
    () => str(T.Duration.from("P1Y2M3W4DT5H6M7.008009010S")),
    () => str(T.Duration.from("-P1D")),
    () => str(T.Duration.from("PT0.5H")),
    () => str(T.Duration.from("PT1.5H30M")),
    () => str(T.Duration.from("P")),
    () => str(T.Duration.from("1 day")),
    () => str(T.Duration.from({ hours: 36, minutes: 90 })),
    () => str(T.Duration.from({ hours: 1, minutes: -1 })),
    () => str(T.Duration.from({})),
    () => str(T.Duration.from({ hour: 1 })),
    () => str(T.Duration.from({ hours: 1.5 })),
    () => str(T.Duration.from({ hours: "2" })),
    () => str(T.Duration.from(5)),
    () => str(d.negated()),
    () => str(d.abs()),
    () => str(d.negated().abs()),
    () => str(d.with({ years: 9 })),
    () => str(d.with({ years: -9 })),
    () => str(T.Duration.from("PT1H").add("PT30M")),
    () => str(T.Duration.from("PT1H").add("P1D")),
    () => str(T.Duration.from("PT1H").subtract({ minutes: 90 })),
    () => str(T.Duration.from("P1M").add("P1D")),
    () => str(T.Duration.from({ hours: 49 }).round({ largestUnit: "day" })),
    () => str(T.Duration.from({ hours: 49 }).round("hour")),
    () =>
      str(T.Duration.from({ minutes: 130 }).round({ smallestUnit: "hour", roundingMode: "ceil" })),
    () =>
      str(T.Duration.from({ days: 40 }).round({ largestUnit: "month", relativeTo: "2024-01-01" })),
    () => str(T.Duration.from({ days: 40 }).round({ largestUnit: "month" })),
    () =>
      str(
        T.Duration.from({ days: 40 }).round({
          largestUnit: "year",
          relativeTo: { year: 2024, month: 2, day: 1 },
        }),
      ),
    () =>
      str(
        T.Duration.from({ hours: 25 }).round({
          largestUnit: "day",
          relativeTo: "2024-03-09T12:00[America/New_York]",
        }),
      ),
    () =>
      str(
        T.Duration.from({ hours: 25 }).round({
          largestUnit: "day",
          relativeTo: { year: 2024, month: 3, day: 9, timeZone: "America/New_York" },
        }),
      ),
    () => str(T.Duration.from({ hours: 25 }).round({})),
    () => str(T.Duration.from({ hours: 25 }).round()),
    () => str(T.Duration.from({ hours: 25 }).round({ smallestUnit: "auto" })),
    () => str(T.Duration.from({ hours: 25 }).round({ relativeTo: 5 })),
    () => T.Duration.from({ hours: 25 }).total("day"),
    () => T.Duration.from({ hours: 25 }).total({ unit: "minute" }),
    () => T.Duration.from({ days: 45 }).total({ unit: "month", relativeTo: "2024-01-01" }),
    () => T.Duration.from({ days: 45 }).total({ unit: "month" }),
    () => T.Duration.from({ hours: 25 }).total(),
    () => T.Duration.from({ hours: 25 }).total({}),
    () => T.Duration.from({ hours: 25 }).total(5),
    () => [
      T.Duration.compare("PT1H", "PT60M"),
      T.Duration.compare("PT2H", "PT60M"),
      T.Duration.compare("P1D", "PT24H"),
    ],
    () => T.Duration.compare("P1M", "P30D"),
    () => T.Duration.compare("P1M", "P30D", { relativeTo: "2024-02-01" }),
    () => T.Duration.compare("P1M", "P30D", 5),
    () => [
      d.toString(),
      T.Duration.from("PT1.5S").toString({ fractionalSecondDigits: 3 }),
      T.Duration.from("PT1.123456S").toString({ smallestUnit: "millisecond" }),
      T.Duration.from("PT1.5S").toString({ fractionalSecondDigits: 0, roundingMode: "halfExpand" }),
      T.Duration.from("PT0S").toString(),
      T.Duration.from("-PT0.000001S").toString(),
      T.Duration.from({ milliseconds: 1500 }).toString(),
      T.Duration.from({ seconds: -1, milliseconds: -500 }).toString(),
    ],
    () => T.Duration.from("PT1S").toString({ smallestUnit: "minute" }),
    () => T.Duration.from("PT1S").toString({ smallestUnit: "day" }),
    () => [d.toJSON(), d.sign, d.blank, new T.Duration().blank, d.negated().sign],
    () => d.valueOf(),
  ]);
});

export const yearMonthAndMonthDay = query(() =>
  each([
    () =>
      fields(new T.PlainYearMonth(2024, 2), [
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
    () => str(new T.PlainYearMonth(2024, 2)),
    () => str(new T.PlainYearMonth(2024, 2, "gregory")),
    () => str(new T.PlainYearMonth(2024, 2, "hebrew", 15)),
    () => str(new T.PlainYearMonth(2024, 13)),
    () => str(new T.PlainYearMonth(2024, 2, undefined, 30)),
    () => str(T.PlainYearMonth.from("2024-02")),
    () => str(T.PlainYearMonth.from("2024-02-15")),
    () => str(T.PlainYearMonth.from("2024-02-15[u-ca=japanese]")),
    () => str(T.PlainYearMonth.from({ year: 2024, month: 14 })),
    () => str(T.PlainYearMonth.from({ year: 2024, month: 14 }, { overflow: "reject" })),
    () => str(T.PlainYearMonth.from({ year: 2024, monthCode: "M03" })),
    () => str(T.PlainYearMonth.from("2024-02").add({ months: 11 })),
    () => str(T.PlainYearMonth.from("2024-02").subtract({ years: 1, months: 1 })),
    () => str(T.PlainYearMonth.from("2024-02").add({ days: 40 })),
    () => str(T.PlainYearMonth.from("2024-02").until("2026-05")),
    () => str(T.PlainYearMonth.from("2024-02").until("2026-05", { largestUnit: "month" })),
    () => str(T.PlainYearMonth.from("2024-02").since("2020-01", { smallestUnit: "year" })),
    () => str(T.PlainYearMonth.from("2024-02").with({ month: 12 })),
    () => str(T.PlainYearMonth.from("2024-02").toPlainDate({ day: 29 })),
    () => str(T.PlainYearMonth.from("2023-02").toPlainDate({ day: 29 })),
    () => str(T.PlainYearMonth.from("2023-02").toPlainDate(5)),
    () => [
      T.PlainYearMonth.from("2024-02").equals("2024-02"),
      T.PlainYearMonth.compare("2024-02", "2024-03"),
    ],
    () => [
      T.PlainYearMonth.from("2024-02").toString({ calendarName: "always" }),
      T.PlainYearMonth.from("2024-02").toJSON(),
    ],
    () => fields(new T.PlainMonthDay(2, 29), ["calendarId", "monthCode", "day"]),
    () => str(new T.PlainMonthDay(2, 29)),
    () => str(new T.PlainMonthDay(2, 30)),
    () => str(new T.PlainMonthDay(2, 29, "gregory")),
    () => str(new T.PlainMonthDay(2, 29, undefined, 2023)),
    () => str(T.PlainMonthDay.from("02-29")),
    () => str(T.PlainMonthDay.from("--02-29")),
    () => str(T.PlainMonthDay.from("2024-02-29")),
    () => str(T.PlainMonthDay.from({ month: 2, day: 30 })),
    () => str(T.PlainMonthDay.from({ month: 2, day: 30 }, { overflow: "reject" })),
    () => str(T.PlainMonthDay.from({ monthCode: "M02", day: 29 })),
    () => str(T.PlainMonthDay.from({ monthCode: "M05L", day: 1, calendar: "hebrew" })),
    () => str(T.PlainMonthDay.from({ day: 1 })),
    () => str(T.PlainMonthDay.from("02-29").with({ day: 1 })),
    () => str(T.PlainMonthDay.from("02-29").toPlainDate({ year: 2023 })),
    () => str(T.PlainMonthDay.from("02-29").toPlainDate({ year: 2024 })),
    () => str(T.PlainMonthDay.from("02-29").toPlainDate({})),
    () => [
      T.PlainMonthDay.from("02-29").equals("02-29"),
      T.PlainMonthDay.from("02-29").toString({ calendarName: "always" }),
    ],
    () => T.PlainMonthDay.from("02-29").valueOf(),
  ]),
);

export const receivers = query(() =>
  each([
    () => T.PlainDate.prototype.add.call(new T.PlainTime(), { days: 1 }),
    () => get(T.PlainDate.prototype, "year", {}),
    () => get(T.PlainDate.prototype, "yearOfWeek", 1),
    () => get(T.ZonedDateTime.prototype, "timeZoneId", {}),
    () => get(T.ZonedDateTime.prototype, "epochNanoseconds", {}),
    () => get(T.Duration.prototype, "sign", null),
    () => T.Instant.prototype.toString.call("x"),
    () => T.PlainMonthDay(),
    () => {
      const Base: new (...args: unknown[]) => any = T.PlainDate;
      class Mine extends Base {}
      const m = new Mine(2020, 1, 1);
      return [
        m instanceof Mine,
        m instanceof T.PlainDate,
        m.add({ days: 1 }) instanceof Mine,
        str(m),
      ];
    },
    () => T.PlainDate.prototype.constructor === T.PlainDate,
    () => Object.getPrototypeOf(new T.PlainDate(2020, 1, 1)) === T.PlainDate.prototype,
  ]),
);

export const toLocaleStrings = query(() =>
  each([
    () => new T.PlainDate(2024, 1, 1).toLocaleString(),
    () => new T.PlainDate(2024, 1, 1).toLocaleString("de-DE", { month: "long" }),
    () => new T.PlainTime(13, 5).toLocaleString("en-US"),
    () => new T.PlainDateTime(2024, 1, 1, 13, 5).toLocaleString("en-GB"),
    () => T.Instant.from("2024-01-01T00:00Z").toLocaleString("en-US", { timeZone: "UTC" }),
    () => T.ZonedDateTime.from("2024-01-01T00:00[Asia/Tokyo]").toLocaleString("ja-JP"),
    () => T.PlainYearMonth.from("2024-01").toLocaleString("en-US"),
    () => T.PlainMonthDay.from("01-05").toLocaleString("en-US"),
    () => T.Duration.from("PT1H30M").toLocaleString("en-US"),
  ]),
);

export const objects = query(() =>
  each([
    () => Object.keys(new T.PlainDate(2024, 1, 1)),
    () => Object.getOwnPropertyNames(new T.PlainDate(2024, 1, 1)),
    () => Reflect.ownKeys(new T.Instant(0n)).length,
    () =>
      JSON.stringify([
        new T.PlainDate(2024, 1, 1),
        new T.Duration(1),
        new T.Instant(0n),
        new T.PlainTime(1),
      ]),
    () => T.PlainDate.prototype.year,
    () => new T.PlainDate(2024, 1, 1) instanceof T.PlainDate,
    () => Object.getPrototypeOf(T.PlainDate.prototype) === Object.prototype,
    () => Object.getPrototypeOf(T.PlainDate) === Function.prototype,
    () => typeof T.PlainDate.prototype.constructor,
    () => Object.isExtensible(new T.PlainDate(2024, 1, 1)),
    () => {
      const d: any = new T.PlainDate(2024, 1, 1);
      d.extra = 1;
      return [d.extra, Object.keys(d)];
    },
    () => {
      console.log(new T.PlainDate(2024, 1, 1));
      console.log(new T.Duration(1, 2));
      console.log(T.Now);
      console.log(T);
      return "logged";
    },
    () => structuredClone(new T.PlainDate(2024, 1, 1)),
    () => String(Object.getOwnPropertyDescriptor(T, "Now")?.writable),
    () => {
      const saved = T.Now;
      T.Now = 5;
      const changed = T.Now;
      T.Now = saved;
      return changed;
    },
  ]),
);
