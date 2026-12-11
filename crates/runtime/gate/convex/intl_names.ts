// docs/spec/runtime/intl.yaml, Data; docs/spec/runtime/engine.yaml, Gate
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
  "pt-BR",
  "ru",
];
const LANGUAGES = [
  "en",
  "en-US",
  "en-GB",
  "fr-CA",
  "zh-Hans",
  "zh-Hant-TW",
  "sr-Latn",
  "es-419",
  "de-CH",
  "pt-BR",
  "nl-BE",
  "ar-001",
  "tlh",
  "und",
  "xx",
  "en-Latn-US-u-ca-gregory",
  "en-US-posix",
  "yue",
  "nan",
  "ckb",
  "haw",
];
const REGIONS = [
  "US",
  "GB",
  "DE",
  "CN",
  "TW",
  "HK",
  "MO",
  "PS",
  "CD",
  "CG",
  "MM",
  "419",
  "001",
  "150",
  "ZZ",
  "XK",
  "EU",
  "UN",
  "QO",
];
const SCRIPTS = [
  "Latn",
  "Cyrl",
  "Arab",
  "Hans",
  "Hant",
  "Jpan",
  "Kore",
  "Zzzz",
  "Xxxx",
  "Brai",
  "Qaaa",
];
const CURRENCIES = ["USD", "EUR", "JPY", "CNY", "EGP", "INR", "ILS", "XXX", "ABC", "usd"];
const CALENDARS = [
  "gregory",
  "japanese",
  "buddhist",
  "chinese",
  "islamic-civil",
  "ethioaa",
  "iso8601",
  "roc",
  "xyz",
];
const FIELDS = [
  "era",
  "year",
  "quarter",
  "month",
  "weekOfYear",
  "weekday",
  "day",
  "dayPeriod",
  "hour",
  "minute",
  "second",
  "timeZoneName",
];

const names = (type: string, codes: string[]) =>
  query(() =>
    each(
      LOCALES.flatMap((locale) =>
        (["long", "short", "narrow"] as const).map((style) => () => {
          const d = new Intl.DisplayNames(locale, { type: type as "language", style });
          return codes.map((code) => {
            try {
              return d.of(code);
            } catch (error) {
              return String(error);
            }
          });
        }),
      ),
    ),
  );

export const languages = names("language", LANGUAGES);
export const regions = names("region", REGIONS);
export const scripts = names("script", SCRIPTS);
export const currencies = names("currency", CURRENCIES);
export const calendars = names("calendar", CALENDARS);
export const fields = names("dateTimeField", FIELDS);

export const options = query(() =>
  each([
    () =>
      new Intl.DisplayNames("en", { type: "language", languageDisplay: "standard" }).of("en-GB"),
    () =>
      new Intl.DisplayNames("en", { type: "language", languageDisplay: "standard" }).of(
        "zh-Hant-TW",
      ),
    () =>
      new Intl.DisplayNames("de", { type: "language", languageDisplay: "standard" }).of("fr-CA"),
    () => new Intl.DisplayNames("en", { type: "language", fallback: "none" }).of("xx"),
    () => new Intl.DisplayNames("en", { type: "region", fallback: "none" }).of("QO"),
    () => new Intl.DisplayNames("en", { type: "region", fallback: "none" }).of("AA"),
    () => new Intl.DisplayNames("en", { type: "currency", fallback: "none" }).of("ABC"),
    () => new Intl.DisplayNames("en", { type: "script", fallback: "none" }).of("Qaaa"),
    () => new Intl.DisplayNames("en", { type: "calendar", fallback: "none" }).of("xyz"),
    () => new Intl.DisplayNames("en", { type: "language" }).resolvedOptions(),
    () => new Intl.DisplayNames("ja", { type: "region", style: "short" }).resolvedOptions(),
    () =>
      new Intl.DisplayNames(["xx", "fr-CA"], {
        type: "currency",
        fallback: "none",
      }).resolvedOptions(),
    () => Intl.DisplayNames.supportedLocalesOf(["en", "fr-FR", "xx", "zh-Hant"]),
    () => Object.getOwnPropertyNames(Intl.DisplayNames.prototype),
    () => [Intl.DisplayNames.length, Intl.DisplayNames.prototype.of.length],
  ]),
);

export const errors = query(() =>
  each([
    () => new (Intl.DisplayNames as unknown as new (...args: unknown[]) => unknown)("en"),
    () => new Intl.DisplayNames("en", {} as never),
    () => new Intl.DisplayNames("en", { type: "unit" as "region" }),
    () => new Intl.DisplayNames("en", { type: "region", style: "tiny" as "long" }),
    () => new Intl.DisplayNames("en", { type: "region", fallback: "never" as "none" }),
    () => new Intl.DisplayNames("en", { type: "language", languageDisplay: "x" as "standard" }),
    () => new Intl.DisplayNames("en", "x" as unknown as Intl.DisplayNamesOptions),
    () =>
      (Intl.DisplayNames as unknown as (...args: unknown[]) => unknown)("en", { type: "region" }),
    () => new Intl.DisplayNames("en", { type: "region" }).of("usa"),
    () => new Intl.DisplayNames("en", { type: "region" }).of("u"),
    () => new Intl.DisplayNames("en", { type: "region" }).of("us"),
    () => new Intl.DisplayNames("en", { type: "script" }).of("latn"),
    () => new Intl.DisplayNames("en", { type: "script" }).of("Lat"),
    () => new Intl.DisplayNames("en", { type: "language" }).of("en_US"),
    () => new Intl.DisplayNames("en", { type: "language" }).of("en-u-ca-gregory"),
    () => new Intl.DisplayNames("en", { type: "language" }).of("root"),
    () => new Intl.DisplayNames("en", { type: "language" }).of("i-klingon"),
    () => new Intl.DisplayNames("en", { type: "language" }).of(""),
    () => new Intl.DisplayNames("en", { type: "currency" }).of("US"),
    () => new Intl.DisplayNames("en", { type: "calendar" }).of("gregorian"),
    () => new Intl.DisplayNames("en", { type: "calendar" }).of("ab"),
    () => new Intl.DisplayNames("en", { type: "dateTimeField" }).of("week"),
    () => new Intl.DisplayNames("en", { type: "region" }).of(undefined as unknown as string),
    () => Intl.DisplayNames.prototype.of.call({}, "US"),
  ]),
);
