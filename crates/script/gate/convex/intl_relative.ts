// `Intl.RelativeTimeFormat`, as Convex's V8 answers it with its ICU data.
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
  "en-GB",
  "ko-KR",
  "ru-RU",
  "pl-PL",
  "cy",
];
const UNITS = ["second", "minute", "hour", "day", "week", "month", "quarter", "year"] as const;
const VALUES = [-3, -2, -1, -0, 0, 1, 2, 5, 1.5, 21, 1234.5678];

export const formats = query(() =>
  each(
    LOCALES.flatMap((locale) =>
      (["long", "short", "narrow"] as const).flatMap((style) =>
        (["always", "auto"] as const).map((numeric) => () => {
          const f = new Intl.RelativeTimeFormat(locale, { style, numeric });
          return UNITS.map((unit) => VALUES.map((value) => f.format(value, unit)));
        }),
      ),
    ),
  ),
);

export const parts = query(() =>
  each([
    () => new Intl.RelativeTimeFormat("en").formatToParts(100, "day"),
    () => new Intl.RelativeTimeFormat("en").formatToParts(-1234567.891, "seconds"),
    () => new Intl.RelativeTimeFormat("en", { numeric: "auto" }).formatToParts(-1, "day"),
    () => new Intl.RelativeTimeFormat("de").formatToParts(1.5, "hours"),
    () => new Intl.RelativeTimeFormat("ar-EG").formatToParts(3, "month"),
    () =>
      new Intl.RelativeTimeFormat("en", { numberingSystem: "arab" } as never).formatToParts(
        12345,
        "year",
      ),
    () => new Intl.RelativeTimeFormat("es").formatToParts(10000, "minute"),
    () => new Intl.RelativeTimeFormat("ja", { numeric: "auto" }).formatToParts(0, "second"),
  ]),
);

export const resolved = query(() =>
  each([
    () => new Intl.RelativeTimeFormat().resolvedOptions(),
    () =>
      new Intl.RelativeTimeFormat("ar-EG", { style: "narrow", numeric: "auto" }).resolvedOptions(),
    () => new Intl.RelativeTimeFormat("en-u-nu-thai").resolvedOptions(),
    () =>
      new Intl.RelativeTimeFormat("en-u-nu-thai", {
        numberingSystem: "arab",
      } as never).resolvedOptions(),
    () =>
      new Intl.RelativeTimeFormat("zh-Hant-TW", {
        numberingSystem: "hanidec",
      } as never).resolvedOptions(),
    () =>
      new Intl.RelativeTimeFormat("zh-Hant-TW", { numberingSystem: "hanidec" } as never).format(
        12,
        "day",
      ),
    () => Intl.RelativeTimeFormat.supportedLocalesOf(["en", "fr-FR", "xx", "zh-Hant"]),
    () => Object.getOwnPropertyNames(Intl.RelativeTimeFormat.prototype),
    () => [
      Intl.RelativeTimeFormat.length,
      Intl.RelativeTimeFormat.prototype.format.length,
      Intl.RelativeTimeFormat.prototype.formatToParts.length,
    ],
  ]),
);

export const errors = query(() =>
  each([
    () => new Intl.RelativeTimeFormat("en", { style: "tiny" as "long" }),
    () => new Intl.RelativeTimeFormat("en", { numeric: "never" as "auto" }),
    () => new Intl.RelativeTimeFormat("en", { numberingSystem: "a" } as never),
    () => new Intl.RelativeTimeFormat("en").format(1, "decade" as "day"),
    () => new Intl.RelativeTimeFormat("en").format(Infinity, "day"),
    () => new Intl.RelativeTimeFormat("en").format(NaN, "day"),
    () => new Intl.RelativeTimeFormat("en").format(1n as unknown as number, "day"),
    () => new Intl.RelativeTimeFormat("en").format("3" as unknown as number, "days"),
    () => new Intl.RelativeTimeFormat("en").format(1, undefined as unknown as "day"),
    () => new Intl.RelativeTimeFormat("en").formatToParts(1, "Day" as "day"),
    () => (Intl.RelativeTimeFormat as unknown as () => unknown)(),
    () => Intl.RelativeTimeFormat.prototype.format.call({}, 1, "day"),
    () => new Intl.RelativeTimeFormat("en").format(1.0049, "day"),
    () => new Intl.RelativeTimeFormat("en", { numeric: "auto" }).format(0.996, "day"),
    () => new Intl.RelativeTimeFormat("en").format(2.0005, "day"),
  ]),
);
