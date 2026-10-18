// `Intl.DurationFormat` and `Temporal.Duration.prototype.toLocaleString`, as Convex's V8 answers them.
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
  "da",
  "fi",
  "ko",
  "fa",
];
const DURATIONS = [
  { hours: 1, minutes: 30 },
  {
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
  },
  { seconds: 0 },
  { days: -2, hours: -3 },
  { minutes: 5, seconds: 3, milliseconds: 250 },
  { hours: 12345, minutes: 1 },
];

export const formats = query(() =>
  each(
    LOCALES.flatMap((locale) =>
      (["long", "short", "narrow", "digital"] as const).map((style) => () => {
        const f = new (Intl as any).DurationFormat(locale, { style });
        return DURATIONS.map((d) => f.format(d));
      }),
    ),
  ),
);

export const options = query(() =>
  each(
    [
      { style: "digital", hours: "2-digit" },
      { style: "digital", fractionalDigits: 3 },
      { style: "digital", fractionalDigits: 0 },
      { style: "digital", hoursDisplay: "always" },
      { style: "long", milliseconds: "numeric" },
      { style: "short", seconds: "numeric" },
      { style: "short", minutes: "numeric", seconds: "2-digit" },
      { style: "narrow", hours: "numeric", minutesDisplay: "always" },
      { style: "long", daysDisplay: "always", hoursDisplay: "always" },
      { style: "digital", microseconds: "long" },
      { numberingSystem: "arab", style: "digital" },
    ].map((o) => () => {
      const f = new (Intl as any).DurationFormat("en", o);
      return [f.resolvedOptions(), DURATIONS.map((d) => f.format(d))];
    }),
  ),
);

export const parts = query(() =>
  each([
    () =>
      new (Intl as any).DurationFormat("en").formatToParts({ hours: 1, minutes: 30, seconds: 5 }),
    () =>
      new (Intl as any).DurationFormat("en", { style: "digital" }).formatToParts({
        hours: 1,
        minutes: 30,
        seconds: 5,
        milliseconds: 25,
      }),
    () =>
      new (Intl as any).DurationFormat("de", { style: "long" }).formatToParts({
        days: -1,
        hours: -2,
      }),
    () =>
      new (Intl as any).DurationFormat("en", { style: "digital" }).formatToParts({
        days: 3,
        hours: 4,
        minutes: 5,
      }),
  ]),
);

export const inputs = query(() =>
  each([
    () => new (Intl as any).DurationFormat("en").format("PT1H30M"),
    () => new (Intl as any).DurationFormat("en").format({}),
    () => new (Intl as any).DurationFormat("en").format({ hours: 1.5 }),
    () => new (Intl as any).DurationFormat("en").format({ hours: 1, minutes: -1 }),
    () => new (Intl as any).DurationFormat("en").format(5),
    () => new (Intl as any).DurationFormat("en").format(undefined),
    () => new (Intl as any).DurationFormat("en").format(Temporal.Duration.from("P1DT2H")),
    () => Temporal.Duration.from("PT1H30M").toLocaleString("en-US"),
    () => Temporal.Duration.from("PT1H30M").toLocaleString("de", { style: "long" }),
    () => Temporal.Duration.from("PT1H30M").toLocaleString("en", { style: "x" } as never),
  ]),
);

export const errors = query(() =>
  each([
    () => new (Intl as any).DurationFormat("en", { style: "tiny" }),
    () => new (Intl as any).DurationFormat("en", { hours: "fractional" }),
    () =>
      new (Intl as any).DurationFormat("en", {
        milliseconds: "numeric",
        millisecondsDisplay: "always",
      }),
    () => new (Intl as any).DurationFormat("en", { seconds: "numeric", milliseconds: "long" }),
    () => new (Intl as any).DurationFormat("en", { hours: "numeric", minutes: "long" }),
    () => new (Intl as any).DurationFormat("en", { fractionalDigits: 10 }),
    () => new (Intl as any).DurationFormat("en", "x"),
    () => (Intl as any).DurationFormat(),
    () => (Intl as any).DurationFormat.prototype.format.call({}, {}),
    () => Object.getOwnPropertyNames((Intl as any).DurationFormat.prototype),
    () => (Intl as any).DurationFormat.supportedLocalesOf(["en", "xx"]),
    () => new (Intl as any).DurationFormat().resolvedOptions(),
  ]),
);
