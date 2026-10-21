// `Intl.NumberFormat`, `Intl.PluralRules` and the language's number formatting, as Convex's V8
// answers them with its ICU data.
import { each, query } from "./lib.ts";

const I = Intl as unknown as Record<string, any>;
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
  "es",
  "en-IN",
  "de-CH",
  "fa",
  "bn",
  "pt-BR",
  "ru",
  "it",
  "pl",
  "sv",
  "tr",
  "ko",
  "th",
  "en-GB",
];
const VALUES = [
  0,
  -0,
  1,
  -1,
  1234.5,
  -1234.5,
  1234567.891,
  0.000123,
  0.5,
  1.005,
  2.5,
  1e21,
  1e-7,
  123456789012345680000,
  2 ** 53,
  0.1 + 0.2,
  NaN,
  Infinity,
  -Infinity,
];

const format = (locales: string | string[] | undefined, options: object, values = VALUES) => {
  const formatter = new Intl.NumberFormat(locales, options);
  return values.map((value) => formatter.format(value));
};

export const decimal = query(() =>
  each([...LOCALES, ...MORE].map((locale) => () => format(locale, {}))),
);

export const decimalOptions = query(() =>
  each(
    [
      { maximumFractionDigits: 0 },
      { minimumFractionDigits: 2 },
      { minimumFractionDigits: 2, maximumFractionDigits: 4 },
      { maximumSignificantDigits: 3 },
      { minimumSignificantDigits: 5 },
      { minimumSignificantDigits: 2, maximumSignificantDigits: 4 },
      { minimumIntegerDigits: 4 },
      { maximumFractionDigits: 1, roundingMode: "ceil" },
      { maximumFractionDigits: 1, roundingMode: "floor" },
      { maximumFractionDigits: 1, roundingMode: "expand" },
      { maximumFractionDigits: 1, roundingMode: "trunc" },
      { maximumFractionDigits: 1, roundingMode: "halfCeil" },
      { maximumFractionDigits: 1, roundingMode: "halfFloor" },
      { maximumFractionDigits: 0, roundingMode: "halfEven" },
      { maximumFractionDigits: 0, roundingMode: "halfTrunc" },
      { maximumFractionDigits: 2, minimumFractionDigits: 2, roundingIncrement: 5 },
      { maximumFractionDigits: 2, minimumFractionDigits: 2, roundingIncrement: 25 },
      { maximumFractionDigits: 1, minimumFractionDigits: 1, roundingIncrement: 50 },
      { maximumSignificantDigits: 2, maximumFractionDigits: 2, roundingPriority: "morePrecision" },
      { maximumSignificantDigits: 2, maximumFractionDigits: 2, roundingPriority: "lessPrecision" },
      { minimumFractionDigits: 2, trailingZeroDisplay: "stripIfInteger" },
      { useGrouping: false },
      { useGrouping: "min2" },
      { useGrouping: "always" },
      { useGrouping: "auto" },
      { useGrouping: "true" },
      { signDisplay: "always" },
      { signDisplay: "exceptZero" },
      { signDisplay: "never" },
      { signDisplay: "negative" },
    ].map((options) => () => [
      format("en-US", options),
      format("de-DE", options, [1234.5, -0.04, 12345]),
    ]),
  ),
);

export const percent = query(() =>
  each(
    [...LOCALES, "tr", "fa", "sv"].map((locale) => () => [
      format(locale, { style: "percent" }, [0, 0.5, 1, -0.256, 12.3456, NaN]),
      format(
        locale,
        { style: "percent", maximumFractionDigits: 2, signDisplay: "exceptZero" },
        [0.12345, -0.5, 0],
      ),
    ]),
  ),
);

const CURRENCIES = [
  "USD",
  "EUR",
  "JPY",
  "INR",
  "EGP",
  "ILS",
  "CNY",
  "GBP",
  "CHF",
  "BHD",
  "MXN",
  "CAD",
];

export const currency = query(() =>
  each(
    LOCALES.map(
      (locale) => () =>
        CURRENCIES.map((currency) =>
          format(locale, { style: "currency", currency }, [1234.5, -0.5, 0, 1e6]),
        ),
    ),
  ),
);

export const currencyDisplay = query(() =>
  each(
    ["code", "symbol", "narrowSymbol", "name"].flatMap((currencyDisplay) =>
      ["en-US", "de-DE", "ja-JP", "ar-EG", "he-IL", "es-419", "fr-FR"].map(
        (locale) => () =>
          ["USD", "EUR", "JPY", "MXN", "EGP"].map((currency) =>
            format(locale, { style: "currency", currency, currencyDisplay }, [1, 1234.5, -2]),
          ),
      ),
    ),
  ),
);

export const currencySign = query(() =>
  each(
    ["en-US", "de-DE", "ja-JP", "fr-FR", "zh-Hans-CN", "he-IL"].map((locale) => () => [
      format(
        locale,
        { style: "currency", currency: "USD", currencySign: "accounting" },
        [-1234.5, 1234.5, 0],
      ),
      format(
        locale,
        { style: "currency", currency: "EUR", currencySign: "accounting", signDisplay: "always" },
        [-1, 1, 0],
      ),
      format(
        locale,
        { style: "currency", currency: "USD", signDisplay: "exceptZero" },
        [-1, 1, 0, -0],
      ),
    ]),
  ),
);

const UNITS = [
  "kilometer-per-hour",
  "celsius",
  "liter",
  "megabyte",
  "percent",
  "byte",
  "mile",
  "second",
  "hour",
  "day",
  "kilogram",
  "foot",
  "fluid-ounce",
  "meter-per-second",
  "liter-per-kilometer",
];

export const unit = query(() =>
  each(
    ["short", "narrow", "long"].flatMap((unitDisplay) =>
      ["en-US", "de-DE", "ja-JP", "fr-FR", "ar-EG", "es-419", "hi-IN"].map(
        (locale) => () =>
          UNITS.map((unit) =>
            format(locale, { style: "unit", unit, unitDisplay }, [1, 2.5, 1234, -1]),
          ),
      ),
    ),
  ),
);

export const notation = query(() =>
  each(
    [
      { notation: "compact" },
      { notation: "compact", compactDisplay: "long" },
      { notation: "scientific" },
      { notation: "engineering" },
      { notation: "scientific", maximumSignificantDigits: 2 },
      { notation: "compact", maximumFractionDigits: 2 },
      { notation: "compact", style: "currency", currency: "USD" },
      { notation: "compact", compactDisplay: "long", style: "unit", unit: "byte" },
    ].flatMap((options) =>
      ["en-US", "de-DE", "ja-JP", "zh-Hans-CN", "hi-IN", "es-419", "fr-FR", "ar-EG"].map(
        (locale) => () =>
          format(
            locale,
            options,
            [0, 1, 999, 1000, 1234, 99999, 123456, 1234567, 1.5e9, -2.5e12, 1e15, 0.0012],
          ),
      ),
    ),
  ),
);

export const exact = query(() =>
  each([
    () => new Intl.NumberFormat("en-US").format(12345678901234567890n),
    () => new Intl.NumberFormat("de-DE").format(-12345678901234567890n),
    () =>
      new Intl.NumberFormat("en-US").format("12345678901234567890.123456789" as unknown as number),
    () =>
      new Intl.NumberFormat("en-US", { maximumFractionDigits: 20 }).format(
        "0.1000000000000000055511151231257827" as unknown as number,
      ),
    () => new Intl.NumberFormat("en-US").format("1e1000" as unknown as number),
    () => new Intl.NumberFormat("en-US").format("-Infinity" as unknown as number),
    () => new Intl.NumberFormat("en-US").format("  42  " as unknown as number),
    () => new Intl.NumberFormat("en-US").format("0x1F" as unknown as number),
    () => new Intl.NumberFormat("en-US").format("abc" as unknown as number),
    () => new Intl.NumberFormat("en-US").format("" as unknown as number),
    () => new I.NumberFormat("en-US").format(),
    () => new Intl.NumberFormat("en-US").format(null as unknown as number),
    () => new Intl.NumberFormat("en-US").format(true as unknown as number),
    () => new Intl.NumberFormat("en-US", { style: "percent" }).format(1n as unknown as number),
    () => new Intl.NumberFormat("en-US", { maximumSignificantDigits: 3 }).format(987654321n),
  ]),
);

export const parts = query(() =>
  each(
    [
      ["en-US", {}, -1234567.891],
      ["de-DE", { style: "currency", currency: "EUR" }, -1234.5],
      ["ja-JP", { style: "currency", currency: "JPY" }, 1234],
      ["ar-EG", {}, -1234.5],
      ["en-US", { style: "percent", signDisplay: "always" }, 0.25],
      ["en-US", { notation: "compact" }, 1234567],
      ["en-US", { notation: "scientific" }, -0.00012],
      ["en-US", { style: "unit", unit: "kilometer-per-hour", unitDisplay: "long" }, 50],
      ["en-US", { style: "currency", currency: "USD", currencySign: "accounting" }, -5],
      ["en-US", {}, NaN],
      ["en-US", {}, -Infinity],
      ["fr-FR", {}, 1234567.5],
      ["hi-IN", {}, 12345678],
      ["he-IL", { style: "currency", currency: "ILS" }, -12.5],
      ["en-US", { style: "currency", currency: "USD", currencyDisplay: "name" }, 1],
    ].map(
      ([locale, options, value]) =>
        () =>
          new Intl.NumberFormat(locale as string, options as object).formatToParts(value as number),
    ),
  ),
);

export const ranges = query(() =>
  each([
    () => new Intl.NumberFormat("en-US").formatRange(3, 5),
    () => new Intl.NumberFormat("en-US", { style: "currency", currency: "USD" }).formatRange(3, 5),
    () =>
      new Intl.NumberFormat("en-US", {
        style: "currency",
        currency: "USD",
        maximumFractionDigits: 0,
      }).formatRange(2.9, 3.1),
    () => new Intl.NumberFormat("de-DE", { style: "currency", currency: "EUR" }).formatRange(3, 5),
    () => new Intl.NumberFormat("ja-JP").formatRange(1000, 5000),
    () => new Intl.NumberFormat("en-US", { style: "percent" }).formatRange(0.1, 0.2),
    () => new Intl.NumberFormat("en-US").formatRange(-5, -3),
    () => new Intl.NumberFormat("en-US").formatRange(5, 3),
    () => new Intl.NumberFormat("en-US", { notation: "compact" }).formatRange(1000, 5000),
    () => new Intl.NumberFormat("en-US").formatRangeToParts(1, 5),
    () =>
      new Intl.NumberFormat("en-US", { style: "currency", currency: "EUR" }).formatRangeToParts(
        1,
        5,
      ),
    () => new Intl.NumberFormat("en-US").formatRange(1, NaN),
    () => new Intl.NumberFormat("en-US").formatRange(undefined as unknown as number, 2),
    () => new Intl.NumberFormat("en-US").formatRange(1n, 10n),
    () => new Intl.NumberFormat("fr-FR", { style: "unit", unit: "kilometer" }).formatRange(1, 2),
  ]),
);

export const resolved = query(() =>
  each(
    [
      ["en-US", {}],
      ["de-DE", { style: "percent" }],
      ["ja-JP", { style: "currency", currency: "jpy" }],
      ["ar-EG", {}],
      ["ar-EG", { numberingSystem: "latn" }],
      ["ar-EG-u-nu-latn", {}],
      ["en-u-nu-thai", {}],
      ["en-u-nu-thai", { numberingSystem: "arab" }],
      ["en", { numberingSystem: "bogus" }],
      ["hi-IN", { style: "unit", unit: "kilometer-per-hour", unitDisplay: "long" }],
      ["en", { notation: "compact" }],
      ["en", { notation: "compact", maximumFractionDigits: 1 }],
      ["en", { notation: "scientific", minimumSignificantDigits: 2 }],
      ["en", { maximumSignificantDigits: 3, roundingPriority: "lessPrecision" }],
      [
        "en",
        {
          minimumFractionDigits: 2,
          maximumFractionDigits: 2,
          roundingIncrement: 5,
          roundingMode: "halfEven",
        },
      ],
      [
        "en",
        { useGrouping: false, signDisplay: "negative", trailingZeroDisplay: "stripIfInteger" },
      ],
      [
        "en",
        { style: "currency", currency: "USD", currencyDisplay: "name", currencySign: "accounting" },
      ],
      ["zh-Hans-CN", {}],
      ["xx", {}],
    ].map(
      ([locale, options]) =>
        () =>
          new Intl.NumberFormat(locale as string, options as object).resolvedOptions(),
    ),
  ),
);

export const errors = query(() =>
  each([
    () => new I.NumberFormat("en", { style: "money" }),
    () => new Intl.NumberFormat("en", { style: "currency" }),
    () => new Intl.NumberFormat("en", { currency: "US" }),
    () => new Intl.NumberFormat("en", { style: "unit" }),
    () => new Intl.NumberFormat("en", { style: "unit", unit: "furlong" }),
    () => new Intl.NumberFormat("en", { style: "unit", unit: "meter-per-furlong" }),
    () => new Intl.NumberFormat("en", { maximumFractionDigits: 101 }),
    () => new Intl.NumberFormat("en", { minimumFractionDigits: 3, maximumFractionDigits: 1 }),
    () => new Intl.NumberFormat("en", { minimumSignificantDigits: 0 }),
    () => new I.NumberFormat("en", { roundingIncrement: 3 }),
    () => new Intl.NumberFormat("en", { roundingIncrement: 5 }),
    () => new Intl.NumberFormat("en", { roundingIncrement: 5, maximumSignificantDigits: 2 }),
    () => new I.NumberFormat("en", { roundingMode: "round" }),
    () => new I.NumberFormat("en", { notation: "short" }),
    () => new I.NumberFormat("en", { useGrouping: "yes" }),
    () => new Intl.NumberFormat("en", { numberingSystem: "a!" }),
    () => new Intl.NumberFormat("en", { minimumIntegerDigits: 22 }),
    () => Intl.NumberFormat.prototype.format,
    () => Intl.NumberFormat.prototype.resolvedOptions.call({}),
    () => new I.NumberFormat().formatRange(1),
    () => new Intl.NumberFormat().format(Symbol() as unknown as number),
  ]),
);

export const shape = query(() =>
  each([
    () => Object.getOwnPropertyNames(Intl.NumberFormat.prototype),
    () => Object.getOwnPropertyNames(Intl.PluralRules.prototype),
    () => [Intl.NumberFormat.length, Intl.PluralRules.length, Intl.NumberFormat.name],
    () => Object.prototype.toString.call(new Intl.NumberFormat()),
    () => {
      const f = new Intl.NumberFormat("de").format;
      return [
        f.name,
        f.length,
        f(1234.5),
        f === new Intl.NumberFormat("de").format,
        [1, 2, 3000].map(f),
      ];
    },
    () => (Intl.NumberFormat as unknown as () => Intl.NumberFormat)().format(1234),
    () => Reflect.apply(Intl.PluralRules, undefined, []),
    () => {
      class Sub extends Intl.NumberFormat {}
      return new Sub("fr").format(1234.5);
    },
  ]),
);

export const toLocale = query(() =>
  each([
    () => (1234.5).toLocaleString(),
    () => (1234.5).toLocaleString("de-DE"),
    () => (1234.5).toLocaleString("ar-EG"),
    () => (1234.5).toLocaleString("en-IN", { style: "currency", currency: "INR" }),
    () => (0.256).toLocaleString(undefined, { style: "percent" }),
    () => (-0).toLocaleString(),
    () => NaN.toLocaleString("fr"),
    () => (123456789.123456).toLocaleString("ja-JP"),
    () => 12345678901234567890n.toLocaleString(),
    () => 12345678901234567890n.toLocaleString("hi-IN"),
    () => (-5n).toLocaleString("de", { style: "currency", currency: "EUR" }),
    () => Number.prototype.toLocaleString.call("1"),
    () => BigInt.prototype.toLocaleString.call(1),
    () => Reflect.apply(Number.prototype.toLocaleString, 1, ["en", { style: "bogus" }]),
    () => [Number.prototype.toLocaleString.length, BigInt.prototype.toLocaleString.length],
  ]),
);

const PLURAL = [
  0, 1, 2, 3, 4, 5, 6, 10, 11, 12, 20, 21, 22, 100, 101, 102, 1000000, 0.5, 1.5, 2.25, -1,
];

export const plurals = query(() =>
  each(
    [...LOCALES, "ru", "pl", "cy", "ga", "fr", "pt", "lt", "sl", "ar", "en"].flatMap((locale) => [
      () => PLURAL.map((n) => new Intl.PluralRules(locale).select(n)),
      () => PLURAL.map((n) => new Intl.PluralRules(locale, { type: "ordinal" }).select(n)),
    ]),
  ),
);

export const pluralOptions = query(() =>
  each([
    () => new Intl.PluralRules("en").resolvedOptions(),
    () => new Intl.PluralRules("ar-EG").resolvedOptions(),
    () => new Intl.PluralRules("ru", { type: "ordinal" }).resolvedOptions(),
    () => new Intl.PluralRules("en", { minimumFractionDigits: 1 }).select(1),
    () => new Intl.PluralRules("en", { maximumSignificantDigits: 1 }).select(1.4),
    () => new I.PluralRules("en", { notation: "compact" }).resolvedOptions(),
    () => new I.PluralRules("fr", { notation: "compact" }).select(1e6),
    () => new I.PluralRules("en").selectRange(1, 2),
    () => new I.PluralRules("fr").selectRange(0, 1),
    () => new I.PluralRules("ar").selectRange(1, 100),
    () => new I.PluralRules("en").selectRange(1, NaN),
    () => new Intl.PluralRules("en").select("1" as unknown as number),
    () => new I.PluralRules("en", { type: "cardinal2" }),
    () => new Intl.PluralRules("en").select(1n as unknown as number),
    () => Intl.PluralRules.prototype.select.call({}, 1),
  ]),
);
