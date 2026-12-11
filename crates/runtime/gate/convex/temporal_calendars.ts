// docs/spec/runtime/globals.yaml, Temporal; docs/spec/runtime/engine.yaml, Gate
import { each, query } from "./lib.ts";

const T = (globalThis as unknown as { Temporal: Record<string, any> }).Temporal;

const str = (value: unknown) => String(value);
const view = (value: any) => [
  str(value),
  value.era,
  value.eraYear,
  value.year,
  value.month,
  value.monthCode,
  value.day,
  value.daysInMonth,
  value.daysInYear,
  value.monthsInYear,
  value.inLeapYear,
  value.weekOfYear,
  value.yearOfWeek,
];

const CALENDARS = [
  "iso8601",
  "gregory",
  "japanese",
  "buddhist",
  "roc",
  "hebrew",
  "chinese",
  "dangi",
  "islamic-civil",
  "islamic-tbla",
  "islamic-umalqura",
  "islamic",
  "islamic-rgsa",
  "persian",
  "indian",
  "coptic",
  "ethiopic",
  "ethioaa",
];

export const identifiers = query(() =>
  each([
    ...CALENDARS.map((id) => () => new T.PlainDate(2024, 1, 1, id).calendarId),
    ...[
      "ISO8601",
      "Gregory",
      "islamicc",
      "ethiopic-amete-alem",
      "julian",
      "u-ca=gregory",
      "2020-01-01[u-ca=roc]",
    ].map((id) => () => new T.PlainDate(2024, 1, 1, id).calendarId),
    ...[
      "ISO8601",
      "2020-01-01[u-ca=roc]",
      "2020-01-01",
      "12:00[u-ca=hebrew]",
      "--01-01[u-ca=japanese]",
      "japanese",
      "",
    ].map(
      (id) => () => T.PlainDate.from({ year: 2024, month: 1, day: 1, calendar: id }).calendarId,
    ),
  ]),
);

export const fieldsPerCalendar = query(() =>
  each(
    CALENDARS.flatMap((id) => [
      () => view(new T.PlainDate(2024, 2, 29, id)),
      () => view(new T.PlainDate(1989, 1, 8, id)),
      () => view(new T.PlainDate(1, 1, 1, id)),
      () => view(new T.PlainDate(-500, 6, 15, id)),
    ]),
  ),
);

export const arithmetic = query(() =>
  each(
    CALENDARS.flatMap((id) => [
      () => str(new T.PlainDate(2024, 1, 31, id).add({ months: 1 })),
      () => str(new T.PlainDate(2024, 1, 31, id).add({ years: 1, months: 13 })),
      () => str(new T.PlainDate(2024, 1, 31, id).add({ months: 1 }, { overflow: "reject" })),
      () =>
        str(
          new T.PlainDate(2024, 1, 31, id).until(new T.PlainDate(2026, 7, 4, id), {
            largestUnit: "year",
          }),
        ),
      () =>
        str(
          new T.PlainDate(2024, 1, 31, id).since(new T.PlainDate(2019, 11, 2, id), {
            largestUnit: "month",
          }),
        ),
      () => str(new T.PlainDate(2024, 3, 1, id).with({ day: 1 })),
      () => str(new T.PlainDate(2024, 3, 1, id).toPlainYearMonth()),
      () => str(new T.PlainDate(2024, 3, 1, id).toPlainMonthDay()),
    ]),
  ),
);

export const bags = query(() =>
  each([
    () =>
      str(
        T.PlainDate.from({ calendar: "japanese", era: "heisei", eraYear: 31, month: 4, day: 30 }),
      ),
    () =>
      str(T.PlainDate.from({ calendar: "japanese", era: "heisei", eraYear: 31, month: 5, day: 1 })),
    () =>
      str(T.PlainDate.from({ calendar: "japanese", era: "showa", eraYear: 64, month: 1, day: 7 })),
    () =>
      str(T.PlainDate.from({ calendar: "japanese", era: "meiji", eraYear: 6, month: 1, day: 1 })),
    () => str(T.PlainDate.from({ calendar: "japanese", era: "bce", eraYear: 1, month: 1, day: 1 })),
    () =>
      str(T.PlainDate.from({ calendar: "japanese", era: "bogus", eraYear: 1, month: 1, day: 1 })),
    () => str(T.PlainDate.from({ calendar: "japanese", eraYear: 1, month: 1, day: 1 })),
    () => str(T.PlainDate.from({ calendar: "japanese", era: "reiwa", month: 1, day: 1 })),
    () =>
      str(
        T.PlainDate.from({
          calendar: "japanese",
          year: 2024,
          era: "reiwa",
          eraYear: 5,
          month: 1,
          day: 1,
        }),
      ),
    () =>
      str(
        T.PlainDate.from({
          calendar: "gregory",
          era: "gregory-inverse",
          eraYear: 1,
          month: 1,
          day: 1,
        }),
      ),
    () => str(T.PlainDate.from({ calendar: "roc", era: "broc", eraYear: 1, month: 1, day: 1 })),
    () => str(T.PlainDate.from({ calendar: "roc", era: "roc", eraYear: 113, month: 1, day: 1 })),
    () =>
      str(T.PlainDate.from({ calendar: "buddhist", era: "be", eraYear: 2567, month: 1, day: 1 })),
    () =>
      str(T.PlainDate.from({ calendar: "coptic", era: "am", eraYear: 1740, month: 13, day: 5 })),
    () =>
      str(T.PlainDate.from({ calendar: "ethiopic", era: "aa", eraYear: 7516, month: 1, day: 1 })),
    () => str(T.PlainDate.from({ calendar: "hebrew", year: 5784, monthCode: "M05L", day: 30 })),
    () => str(T.PlainDate.from({ calendar: "hebrew", year: 5784, month: 6, day: 1 })),
    () => str(T.PlainDate.from({ calendar: "hebrew", year: 5785, month: 13, day: 1 })),
    () =>
      str(
        T.PlainDate.from(
          { calendar: "hebrew", year: 5785, month: 13, day: 1 },
          { overflow: "reject" },
        ),
      ),
    () => str(T.PlainDate.from({ calendar: "chinese", year: 2023, monthCode: "M02L", day: 1 })),
    () => str(T.PlainDate.from({ calendar: "chinese", year: 2024, monthCode: "M02L", day: 1 })),
    () =>
      str(
        T.PlainDate.from(
          { calendar: "chinese", year: 2024, monthCode: "M02L", day: 1 },
          { overflow: "reject" },
        ),
      ),
    () => str(T.PlainDate.from({ calendar: "chinese", year: 2023, month: 3, day: 1 })),
    () =>
      str(
        T.PlainDate.from({
          calendar: "chinese",
          era: "x",
          eraYear: 1,
          year: 2023,
          month: 3,
          day: 1,
        }),
      ),
    () => str(T.PlainDate.from({ calendar: "islamic-umalqura", year: 1446, month: 12, day: 30 })),
    () => str(T.PlainDate.from({ calendar: "persian", year: 1403, month: 12, day: 30 })),
    () => str(T.PlainDate.from({ calendar: "indian", year: 1946, month: 1, day: 1 })),
    () => str(T.PlainMonthDay.from({ calendar: "hebrew", monthCode: "M05L", day: 30 })),
    () => str(T.PlainMonthDay.from({ calendar: "chinese", monthCode: "M04L", day: 1 })),
    () => str(T.PlainMonthDay.from({ calendar: "gregory", month: 2, day: 29, year: 2023 })),
    () => str(T.PlainMonthDay.from({ calendar: "japanese", monthCode: "M02", day: 29 })),
    () => str(T.PlainYearMonth.from({ calendar: "hebrew", year: 5784, monthCode: "M05L" })),
    () => str(T.PlainYearMonth.from({ calendar: "japanese", era: "reiwa", eraYear: 6, month: 2 })),
    () => str(T.PlainYearMonth.from("2024-02-01[u-ca=chinese]")),
    () => str(T.PlainMonthDay.from("2024-02-01[u-ca=chinese]")),
    () => str(T.PlainMonthDay.from("02-01[u-ca=chinese]")),
  ]),
);
