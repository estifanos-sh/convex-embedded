// `Intl.DateTimeFormat` and the `Date` methods that format through it, as Convex's V8 answers
// them with its ICU data and `TZ=UTC`.
import { each, query } from "./lib.ts";

const LOCALES = [
  "en-US",
  "de-DE",
  "fr-FR",
  "ja-JP",
  "ar-EG",
  "hi-IN",
  "zh-Hans-CN",
  "es-419",
  "he-IL",
];
const MORE = [
  "en-GB",
  "ko-KR",
  "ru-RU",
  "pt-BR",
  "it-IT",
  "nl-NL",
  "sv-SE",
  "pl-PL",
  "tr-TR",
  "th-TH",
  "fa-IR",
  "zh-TW",
  "en-IN",
  "es-ES",
];

/** 2024-03-09T14:05:09.123Z, a Saturday. */
const T = Date.UTC(2024, 2, 9, 14, 5, 9, 123);
/** 2023-12-31T23:59:59.999Z, the last moment of a year. */
const EDGE = Date.UTC(2023, 11, 31, 23, 59, 59, 999);
/** 2024-07-01T00:00:00.000Z, at midnight in summer. */
const SUMMER = Date.UTC(2024, 6, 1, 0, 0, 0, 0);

const format = (
  locale: string | undefined,
  options: Intl.DateTimeFormatOptions,
  values = [T, EDGE, SUMMER],
) => {
  const formatter = new Intl.DateTimeFormat(locale, options);
  return values.map((value) => formatter.format(value));
};

export const defaults = query(() =>
  each(
    [...LOCALES, ...MORE].map((locale) => () => {
      const date = new Date(T);
      return [
        date.toLocaleString(locale),
        date.toLocaleDateString(locale),
        date.toLocaleTimeString(locale),
      ];
    }),
  ),
);

export const dateMethods = query(() =>
  each([
    () => new Date(T).toLocaleString(),
    () => new Date(T).toLocaleDateString(),
    () => new Date(T).toLocaleTimeString(),
    () =>
      new Date(T).toLocaleDateString(undefined, {
        weekday: "long",
        year: "numeric",
        month: "long",
        day: "numeric",
      }),
    () => new Date(T).toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" }),
    () => new Date(T).toLocaleDateString("en-US", { timeZone: "America/New_York" }),
    () =>
      new Date(T).toLocaleTimeString("en-US", { timeZone: "Asia/Tokyo", timeZoneName: "short" }),
    () => new Date(T).toLocaleString("en-US", { dateStyle: "medium" }),
    () => new Date(T).toLocaleTimeString("en-US", { dateStyle: "medium" }),
    () => new Date(T).toLocaleDateString("en-US", { timeStyle: "short" }),
    () => new Date(T).toLocaleDateString("en-US", { hour: "numeric" }),
    () => new Date(T).toLocaleTimeString("en-US", { year: "numeric" }),
    () => new Date(NaN).toLocaleString(),
    () => new Date(NaN).toLocaleDateString("de"),
    () => Date.prototype.toLocaleString.call({}),
    () => Date.prototype.toLocaleDateString.call(1),
    () => new Date(-1e14).toLocaleString("en-US"),
    () => new Date(8.64e15).toLocaleString("en-US"),
    () => new Date(-62198755200000).toLocaleString("en-US"),
    () => new Date(T).toLocaleString("en-US", { timeZone: "bogus" }),
    () => [
      Date.prototype.toLocaleString.length,
      Date.prototype.toLocaleDateString.length,
      Date.prototype.toLocaleTimeString.length,
    ],
  ]),
);

export const styles = query(() =>
  each(
    [...LOCALES, "en-GB", "ko-KR", "ru-RU", "th-TH", "fa-IR"].flatMap((locale) =>
      (["full", "long", "medium", "short"] as const).map((style) => () => [
        format(locale, { dateStyle: style }),
        format(locale, { timeStyle: style }),
        format(locale, { dateStyle: style, timeStyle: style }),
        format(locale, { dateStyle: style, timeStyle: "short" }),
      ]),
    ),
  ),
);

const BAGS: Intl.DateTimeFormatOptions[] = [
  { year: "numeric", month: "long", day: "numeric" },
  { year: "numeric", month: "short", day: "numeric" },
  { year: "numeric", month: "numeric", day: "numeric" },
  { year: "2-digit", month: "2-digit", day: "2-digit" },
  { month: "long", day: "numeric" },
  { month: "short", day: "numeric" },
  { month: "numeric", day: "numeric" },
  { year: "numeric", month: "long" },
  { year: "numeric", month: "short" },
  { year: "numeric", month: "2-digit" },
  { month: "long" },
  { month: "narrow" },
  { year: "numeric" },
  { day: "numeric" },
  { weekday: "long" },
  { weekday: "short" },
  { weekday: "narrow" },
  { weekday: "long", year: "numeric", month: "long", day: "numeric" },
  { weekday: "short", month: "short", day: "numeric" },
  { weekday: "long", hour: "numeric", minute: "2-digit" },
  { hour: "numeric" },
  { hour: "numeric", minute: "2-digit" },
  { hour: "2-digit", minute: "2-digit" },
  { hour: "2-digit", minute: "2-digit", second: "2-digit" },
  { minute: "2-digit", second: "2-digit" },
  { hour: "numeric", minute: "numeric", second: "numeric", fractionalSecondDigits: 3 },
  { second: "numeric", fractionalSecondDigits: 2 },
  { year: "numeric", month: "short", day: "numeric", hour: "numeric", minute: "2-digit" },
  {
    year: "numeric",
    month: "long",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  },
  { era: "short", year: "numeric" },
  { era: "long", year: "numeric", month: "long", day: "numeric" },
  { hour: "numeric", dayPeriod: "short" },
  { hour: "numeric", dayPeriod: "long" },
  { dayPeriod: "narrow" },
];

export const bags = query(() =>
  each(
    BAGS.flatMap((options) =>
      ["en-US", "de-DE", "fr-FR", "ja-JP", "zh-Hans-CN", "es-419"].map(
        (locale) => () => format(locale, options),
      ),
    ),
  ),
);

export const bagsMore = query(() =>
  each(
    BAGS.flatMap((options) =>
      ["ar-EG", "hi-IN", "he-IL", "en-GB", "ko-KR", "ru-RU"].map(
        (locale) => () => format(locale, options),
      ),
    ),
  ),
);

export const cycles = query(() =>
  each(
    [
      { hour: "numeric", hour12: true },
      { hour: "numeric", hour12: false },
      { hour: "numeric", minute: "2-digit", hourCycle: "h11" },
      { hour: "numeric", minute: "2-digit", hourCycle: "h12" },
      { hour: "numeric", minute: "2-digit", hourCycle: "h23" },
      { hour: "numeric", minute: "2-digit", hourCycle: "h24" },
      { hour: "2-digit", minute: "2-digit", hour12: false },
      { timeStyle: "short", hour12: false },
      { timeStyle: "short", hourCycle: "h11" },
      { hour: "numeric", hourCycle: "h23", hour12: true },
    ].flatMap((options) =>
      ["en-US", "de-DE", "ja-JP", "en-GB", "ko-KR"].map((locale) => () => [
        format(locale, options as Intl.DateTimeFormatOptions, [T, SUMMER]),
        new Intl.DateTimeFormat(locale, options as Intl.DateTimeFormatOptions).resolvedOptions()
          .hourCycle,
      ]),
    ),
  ),
);

const ZONES = [
  "UTC",
  "America/New_York",
  "America/Los_Angeles",
  "Europe/Berlin",
  "Europe/London",
  "Asia/Tokyo",
  "Asia/Kolkata",
  "Asia/Calcutta",
  "Australia/Lord_Howe",
  "Pacific/Chatham",
  "America/St_Johns",
  "Asia/Kathmandu",
  "Etc/GMT+5",
  "Etc/GMT-14",
  "+05:30",
  "-08:00",
  "+0530",
  "+14",
  "america/new_york",
  "EST",
  "US/Pacific",
  "Antarctica/Troll",
];

export const zones = query(() =>
  each(
    ZONES.map((timeZone) => () => {
      const formatter = new Intl.DateTimeFormat("en-US", {
        timeZone,
        dateStyle: "short",
        timeStyle: "long",
      });
      return [
        formatter.resolvedOptions().timeZone,
        [T, EDGE, SUMMER].map((value) => formatter.format(value)),
      ];
    }),
  ),
);

export const zoneNames = query(() =>
  each(
    (
      ["short", "long", "shortOffset", "longOffset", "shortGeneric", "longGeneric"] as const
    ).flatMap((timeZoneName) =>
      ["en-US", "de-DE", "fr-FR", "ja-JP", "es-419", "en-GB"].map(
        (locale) => () =>
          [
            "America/New_York",
            "Europe/Berlin",
            "Asia/Kolkata",
            "UTC",
            "+05:30",
            "Australia/Sydney",
          ].map((timeZone) =>
            format(locale, { timeZone, timeZoneName, hour: "numeric" }, [T, SUMMER]),
          ),
      ),
    ),
  ),
);

export const calendars = query(() =>
  each(
    [
      "ja-JP-u-ca-japanese",
      "th-TH",
      "th-TH-u-ca-gregory",
      "ar-SA",
      "ar-SA-u-ca-islamic-civil",
      "he-IL-u-ca-hebrew",
      "zh-CN-u-ca-chinese",
      "fa-IR",
      "en-US-u-ca-buddhist",
      "en-US-u-ca-japanese",
      "en-US-u-ca-roc",
      "en-US-u-ca-coptic",
      "en-US-u-ca-ethiopic",
      "en-US-u-ca-indian",
      "en-US-u-ca-iso8601",
      "ko-KR-u-ca-dangi",
    ].map((locale) => () => [
      new Intl.DateTimeFormat(locale).resolvedOptions().calendar,
      format(locale, {}),
      format(locale, { dateStyle: "full" }),
      format(locale, { year: "numeric", month: "long", day: "numeric", era: "short" }),
    ]),
  ),
);

export const numbering = query(() =>
  each(
    [
      "ar-EG",
      "ar-EG-u-nu-latn",
      "hi-IN-u-nu-deva",
      "fa-IR",
      "th-TH-u-nu-thai",
      "zh-CN-u-nu-hanidec",
      "bn-BD",
      "mr-IN",
    ].map((locale) => () => [
      new Intl.DateTimeFormat(locale).resolvedOptions().numberingSystem,
      format(locale, { dateStyle: "medium", timeStyle: "medium" }),
    ]),
  ),
);

export const parts = query(() =>
  each(
    [
      ["en-US", {}],
      ["en-US", { dateStyle: "full", timeStyle: "full" }],
      [
        "en-US",
        {
          hour: "numeric",
          minute: "2-digit",
          second: "2-digit",
          fractionalSecondDigits: 3,
          timeZoneName: "short",
        },
      ],
      ["de-DE", { dateStyle: "long", timeStyle: "short" }],
      ["ja-JP", { year: "numeric", month: "long", day: "numeric", weekday: "short" }],
      ["ar-EG", { dateStyle: "medium" }],
      ["ja-JP-u-ca-japanese", { era: "long", year: "numeric" }],
      ["zh-CN-u-ca-chinese", { year: "numeric", month: "long", day: "numeric" }],
      ["en-US", { hour: "numeric", dayPeriod: "long" }],
      ["he-IL", { dateStyle: "full" }],
    ].map(
      ([locale, options]) =>
        () =>
          new Intl.DateTimeFormat(locale as string, options as object).formatToParts(T),
    ),
  ),
);

export const ranges = query(() =>
  each([
    () => new Intl.DateTimeFormat("en-US").formatRange(T, T + 86400000 * 3),
    () =>
      new Intl.DateTimeFormat("en-US", { dateStyle: "medium" }).formatRange(T, T + 86400000 * 40),
    () =>
      new Intl.DateTimeFormat("en-US", { dateStyle: "long" }).formatRange(T, T + 86400000 * 400),
    () => new Intl.DateTimeFormat("en-US", { timeStyle: "short" }).formatRange(T, T + 3600000),
    () =>
      new Intl.DateTimeFormat("en-US", { hour: "numeric", minute: "numeric" }).formatRange(
        T,
        T + 600000,
      ),
    () =>
      new Intl.DateTimeFormat("en-US", { dateStyle: "medium", timeStyle: "short" }).formatRange(
        T,
        T + 3600000,
      ),
    () =>
      new Intl.DateTimeFormat("de-DE", { dateStyle: "medium" }).formatRange(T, T + 86400000 * 3),
    () =>
      new Intl.DateTimeFormat("ja-JP", {
        year: "numeric",
        month: "long",
        day: "numeric",
      }).formatRange(T, T + 86400000 * 3),
    () => new Intl.DateTimeFormat("en-US").formatRange(T, T),
    () =>
      new Intl.DateTimeFormat("en-US", { month: "short", day: "numeric" }).formatRangeToParts(
        T,
        T + 86400000 * 3,
      ),
    () => new Intl.DateTimeFormat("en-US").formatRange(T, NaN),
    () => new Intl.DateTimeFormat("en-US").formatRange(undefined as unknown as number, T),
    () => new Intl.DateTimeFormat("en-US").formatRange(T + 86400000, T),
  ]),
);

export const resolved = query(() =>
  each(
    [
      ["en-US", {}],
      ["de-DE", { dateStyle: "full", timeStyle: "short" }],
      ["ja-JP", { hour: "numeric", minute: "2-digit" }],
      [
        "en-US",
        {
          weekday: "short",
          year: "2-digit",
          month: "narrow",
          day: "2-digit",
          hour: "2-digit",
          minute: "numeric",
          second: "numeric",
          fractionalSecondDigits: 2,
          timeZoneName: "longGeneric",
          era: "narrow",
        },
      ],
      ["en-US", { month: "long" }],
      ["ar-EG", { timeZone: "Africa/Cairo" }],
      ["th-TH", {}],
      ["zh-TW", { hour12: true, hour: "numeric" }],
      ["en-US", { timeZone: "+05:30" }],
      ["en-US", { timeZone: "asia/kolkata" }],
      ["en-US", { calendar: "japanese", numberingSystem: "thai" }],
      ["en-US-u-ca-buddhist-nu-arab-hc-h23", { hour: "numeric" }],
      ["xx", {}],
      ["en-US", { dayPeriod: "short", hour: "numeric" }],
    ].map(
      ([locale, options]) =>
        () =>
          new Intl.DateTimeFormat(locale as string, options as object).resolvedOptions(),
    ),
  ),
);

export const errors = query(() =>
  each([
    () => new Intl.DateTimeFormat("en", { timeZone: "Mars/Base" }),
    () => new Intl.DateTimeFormat("en", { timeZone: "+25:00" }),
    () => new Intl.DateTimeFormat("en", { dateStyle: "medium", hour: "numeric" }),
    () => new Intl.DateTimeFormat("en", { timeStyle: "medium", year: "numeric" }),
    () => new Intl.DateTimeFormat("en", { dateStyle: "huge" } as never),
    () => new Intl.DateTimeFormat("en", { month: "big" } as never),
    () => new Intl.DateTimeFormat("en", { fractionalSecondDigits: 4 } as never),
    () => new Intl.DateTimeFormat("en", { calendar: "x" }),
    () => new Intl.DateTimeFormat("en", { hourCycle: "h25" as "h23" }),
    () => new Intl.DateTimeFormat("en", { timeZoneName: "full" as "long" }),
    () => new Intl.DateTimeFormat("en", { formatMatcher: "fast" as "basic" }),
    () => new Intl.DateTimeFormat("en").format(NaN),
    () => new Intl.DateTimeFormat("en").format(8.64e15 + 1),
    () => new Intl.DateTimeFormat("en").format(new Date(T)),
    () => new Intl.DateTimeFormat("en").format("2024-03-09" as unknown as number),
    () => new Intl.DateTimeFormat("en").format(1n as unknown as number),
    () => Intl.DateTimeFormat.prototype.format,
    () => Intl.DateTimeFormat.prototype.resolvedOptions.call({}),
    () => Intl.DateTimeFormat.prototype.formatToParts.call({}, T),
    () => Object.getOwnPropertyNames(Intl.DateTimeFormat.prototype),
    () =>
      (Intl.DateTimeFormat as unknown as (...args: unknown[]) => Intl.DateTimeFormat)("de", {
        timeZone: "UTC",
      }).format(T),
    () => {
      const f = new Intl.DateTimeFormat("en-US", { timeZone: "UTC" }).format;
      return [f.name, f.length, f(T), [T, EDGE].map(f)];
    },
  ]),
);

export const dst = query(() =>
  each(
    [
      [
        "America/New_York",
        Date.UTC(2024, 2, 10, 6, 59),
        Date.UTC(2024, 2, 10, 7, 0),
        Date.UTC(2024, 10, 3, 5, 59),
        Date.UTC(2024, 10, 3, 6, 0),
      ],
      [
        "Europe/Berlin",
        Date.UTC(2024, 2, 31, 0, 59),
        Date.UTC(2024, 2, 31, 1, 0),
        Date.UTC(2024, 9, 27, 0, 59),
        Date.UTC(2024, 9, 27, 1, 0),
      ],
      ["Australia/Sydney", Date.UTC(2024, 3, 6, 15, 59), Date.UTC(2024, 3, 6, 16, 0)],
      ["America/Sao_Paulo", Date.UTC(2018, 10, 4, 2, 59), Date.UTC(2018, 10, 4, 3, 0)],
      ["Europe/London", Date.UTC(1970, 0, 1), Date.UTC(1900, 0, 1)],
    ].map(
      ([timeZone, ...values]) =>
        () =>
          format(
            "en-US",
            { timeZone: timeZone as string, dateStyle: "medium", timeStyle: "full" },
            values as number[],
          ),
    ),
  ),
);
