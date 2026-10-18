// `Intl`'s locales and collation, answered as Convex's V8 answers them with its ICU data.
import { each, query } from "./lib.ts";

const I = Intl as unknown as Record<string, any>;

const TAGS = [
  "EN-us",
  "zh-hant-tw",
  "iw",
  "in",
  "sh",
  "no",
  "mo",
  "ji",
  "tl",
  "fil",
  "en-u-kn-true-ca-gregory",
  "de-DE-u-co-phonebk",
  "und",
  "en-x-foo",
  "EN-latn-us-POSIX",
  "sgn-GR",
  "art-lojban",
  "zh-min-nan",
  "i-klingon",
  "en-u-ca-islamicc",
  "en-u-ks-primary",
  "en-SU",
  "en-t-zh",
  "en-a-bbb-u-ca-gregory",
  "ar-u-nu-arab",
  "es-419",
  "cmn",
  "zh-cmn-Hans",
  "en-US-u-va-posix",
  "aar",
  "heb",
  "en-gb-oed",
  "en_US",
  "",
  "x-private",
  "en-",
  "en--US",
  "abcdefghi",
  "en-u-ca",
  "de-u-co-phonebk-kn-true",
  "EN-LATN-US-U-CA-GREGORY",
  "ja-JP-u-ca-japanese-hc-h12",
  "hi-IN",
  "he-IL",
  "zh-Hans-CN",
];

export const shape = query(() =>
  each([
    () => Object.prototype.toString.call(Intl),
    () => Object.getOwnPropertyDescriptor(globalThis, "Intl"),
    () => Object.getOwnPropertyNames(Intl),
    () => Object.getOwnPropertyNames(Intl.Collator.prototype),
    () => Object.getOwnPropertyNames(I.Locale.prototype),
    () => [
      Intl.Collator.length,
      I.Locale.length,
      Intl.getCanonicalLocales.length,
      I.supportedValuesOf.length,
    ],
    () => [Intl.Collator.name, I.Locale.name, Intl.Collator.supportedLocalesOf.name],
    () => Object.prototype.toString.call(new Intl.Collator()),
    () => Object.prototype.toString.call(new I.Locale("en")),
    () => typeof Object.getOwnPropertyDescriptor(Intl.Collator.prototype, "compare")?.get,
    () => Object.getOwnPropertyDescriptor(Intl.Collator, "prototype"),
    () => Intl.Collator.prototype.constructor === Intl.Collator,
    () => "supportedLocalesOf" in I.Locale,
  ]),
);

export const canonicalLocales = query(() =>
  each(TAGS.map((tag) => () => Intl.getCanonicalLocales(tag))),
);

export const canonicalLists = query(() =>
  each([
    () => Intl.getCanonicalLocales(),
    () => Intl.getCanonicalLocales([]),
    () => Intl.getCanonicalLocales(["en-US", "EN-us", "de", "en-us"]),
    () => Intl.getCanonicalLocales({ length: 2, 0: "fr", 1: "it" } as unknown as string[]),
    () => Intl.getCanonicalLocales({ length: 3, 1: "fr" } as unknown as string[]),
    () => Intl.getCanonicalLocales(5 as unknown as string),
    () => Intl.getCanonicalLocales([5] as unknown as string[]),
    () => Intl.getCanonicalLocales([null] as unknown as string[]),
    () => Intl.getCanonicalLocales(null as unknown as string),
    () => Intl.getCanonicalLocales([new I.Locale("de-u-co-phonebk"), "en"]),
    () => Intl.getCanonicalLocales(new I.Locale("ja")),
    () => Intl.getCanonicalLocales([{ toString: () => "fr-FR" }] as unknown as string[]),
  ]),
);

export const supportedValues = query(() =>
  each(
    ["calendar", "collation", "currency", "numberingSystem", "timeZone", "unit", "weekday", ""].map(
      (key) => () => {
        const values: string[] = I.supportedValuesOf(key);
        return [values.length, values.slice(0, 6), values.slice(-3)];
      },
    ),
  ),
);

const REQUESTED = [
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
const ODD = ["xx", "en-ZZ", "de-CH-u-co-phonebk", "zh-Hant", "sr-Latn", "nb", "no", "pt-BR", "tlh"];

export const supportedLocales = query(() =>
  each(
    [
      "Collator",
      "NumberFormat",
      "DateTimeFormat",
      "PluralRules",
      "RelativeTimeFormat",
      "ListFormat",
      "DisplayNames",
      "Segmenter",
      "DurationFormat",
    ].flatMap((name) => [
      () => I[name].supportedLocalesOf([...REQUESTED, ...ODD]),
      () => I[name].supportedLocalesOf("de-AT", { localeMatcher: "lookup" }),
      () => I[name].supportedLocalesOf("de", { localeMatcher: "fit" }),
    ]),
  ),
);

export const localeObjects = query(() =>
  each(
    [
      "en",
      "en-US",
      "de-DE-u-co-phonebk",
      "ja-Jpan-JP-u-ca-japanese-hc-h12-nu-jpan",
      "zh-Hans-CN-u-co-pinyin",
      "ar-EG-u-nu-arab",
      "sr-Latn-RS",
      "en-u-kf",
      "en-u-kn",
      "en-u-kn-false",
      "en-u-fw-mon",
      "de-1996-fonipa",
      "und",
      "iw-IL",
      "en-x-private",
      "es-419-u-ca-gregory",
    ].map((tag) => () => {
      const locale = new I.Locale(tag);
      return [
        String(locale),
        locale.baseName,
        locale.language,
        locale.script,
        locale.region,
        locale.variants,
        locale.calendar,
        locale.caseFirst,
        locale.collation,
        locale.firstDayOfWeek,
        locale.hourCycle,
        locale.numeric,
        locale.numberingSystem,
        String(locale.maximize()),
        String(locale.minimize()),
      ];
    }),
  ),
);

export const localeOptions = query(() =>
  each([
    () => String(new I.Locale("en", { region: "GB", script: "Latn" })),
    () => String(new I.Locale("en-US", { language: "fr" })),
    () =>
      String(new I.Locale("en", { calendar: "buddhist", collation: "emoji", hourCycle: "h23" })),
    () =>
      String(new I.Locale("en", { caseFirst: "upper", numeric: true, numberingSystem: "thai" })),
    () => String(new I.Locale("en", { numeric: false })),
    () => String(new I.Locale("en", { firstDayOfWeek: 1 })),
    () => String(new I.Locale("en", { firstDayOfWeek: "7" })),
    () => String(new I.Locale("en", { firstDayOfWeek: "tue" })),
    () => String(new I.Locale("en-u-ca-gregory", { calendar: "japanese" })),
    () => String(new I.Locale("en", { variants: "fonipa-1996" })),
    () => String(new I.Locale("en", { variants: "fonipa-fonipa" })),
    () => String(new I.Locale("en", { region: "x" })),
    () => String(new I.Locale("en", { language: "abcd" })),
    () => String(new I.Locale("en", { script: "Lat" })),
    () => String(new I.Locale("en", { hourCycle: "h13" })),
    () => String(new I.Locale("en", { caseFirst: "up" })),
    () => String(new I.Locale("en", { calendar: "a" })),
    () => String(new I.Locale("en", { calendar: "islamicc" })),
    () => String(new I.Locale(new I.Locale("de-DE"), { region: "AT" })),
    () => String(new I.Locale("")),
    () => String(new I.Locale(5)),
    () => String(new I.Locale()),
    () => String(new I.Locale("en_US")),
    () => String(new I.Locale("en", null)),
    () => I.Locale("en"),
    () => String(new I.Locale({ toString: () => "it-IT" })),
  ]),
);

export const localeInfo = query(() =>
  each(
    [
      "en-US",
      "en-GB",
      "de-DE",
      "fr-FR",
      "ja-JP",
      "ar-EG",
      "ar-SA",
      "hi-IN",
      "zh-Hans-CN",
      "zh-TW",
      "es-419",
      "he-IL",
      "th-TH",
      "fa-IR",
      "ko",
      "en-u-hc-h23-ca-japanese-nu-thai-co-emoji",
      "en-u-fw-wed",
    ].map((tag) => () => {
      const locale = new I.Locale(tag);
      return [
        locale.getCalendars(),
        locale.getCollations(),
        locale.getHourCycles(),
        locale.getNumberingSystems(),
        locale.getTimeZones()?.slice(0, 4),
        locale.getTextInfo(),
        locale.getWeekInfo(),
      ];
    }),
  ),
);

export const localeReceivers = query(() =>
  each([
    () => I.Locale.prototype.toString.call({}),
    () => I.Locale.prototype.maximize.call("en"),
    () =>
      Object.getOwnPropertyDescriptor(I.Locale.prototype, "language")?.get?.call(
        new Intl.Collator(),
      ),
    () => I.Locale.prototype.getWeekInfo.call(1),
  ]),
);

export const collatorResolved = query(() =>
  each(
    [
      ["en-US"],
      ["de-DE"],
      ["de-u-co-phonebk"],
      ["de", { collation: "phonebk" }],
      ["de-u-co-phonebk", { collation: "eor" }],
      ["de-u-co-phonebk", { collation: "bogus" }],
      ["es", { collation: "trad" }],
      ["sv"],
      ["da"],
      ["th"],
      ["ja-JP"],
      ["zh-Hans-CN"],
      ["zh-TW"],
      ["ar-EG"],
      ["hi-IN"],
      ["he-IL"],
      ["fr-FR", { usage: "search" }],
      ["fr-FR", { usage: "search", sensitivity: "base" }],
      ["en-u-kn-kf-upper"],
      ["en-u-kn-true", { numeric: false }],
      ["en-u-kf-lower", { caseFirst: "upper" }],
      ["en", { sensitivity: "accent", ignorePunctuation: true, numeric: true, caseFirst: "false" }],
      ["en-u-co-standard"],
      ["en-u-co-search"],
      ["xx"],
      [["xx", "fr-CA"]],
      [undefined, { localeMatcher: "lookup" }],
    ].map(
      ([locales, options]) =>
        () =>
          new Intl.Collator(locales as string, options as object).resolvedOptions(),
    ),
  ),
);

export const collatorErrors = query(() =>
  each([
    () => new Intl.Collator("en", { usage: "find" } as never),
    () => new Intl.Collator("en", { sensitivity: "high" } as never),
    () => new Intl.Collator("en", { caseFirst: "true" } as never),
    () => new Intl.Collator("en", { localeMatcher: "best" } as never),
    () => new Intl.Collator("en", { collation: "a" } as never),
    () => new Intl.Collator("en", null as unknown as object),
    () => new Intl.Collator("en-"),
    () => new Intl.Collator(["en", 5] as unknown as string[]),
    () => Intl.Collator.prototype.resolvedOptions.call({}),
    () => Intl.Collator.prototype.resolvedOptions.call(1),
    () => Intl.Collator.prototype.resolvedOptions.call("s"),
    () => Intl.Collator.prototype.resolvedOptions.call(new Map()),
    () => Intl.Collator.prototype.resolvedOptions.call(undefined),
    () => Object.getOwnPropertyDescriptor(Intl.Collator.prototype, "compare")?.get?.call({}),
    () => (Intl.Collator as unknown as () => Intl.Collator)().resolvedOptions().locale,
    () => {
      class Sub extends Intl.Collator {}
      const sub = new Sub("de");
      return [sub instanceof Sub, sub instanceof Intl.Collator, sub.compare("a", "b")];
    },
    () => {
      const compare = new Intl.Collator().compare;
      return [
        compare.name,
        compare.length,
        compare === new Intl.Collator().compare,
        compare("b", "a"),
      ];
    },
  ]),
);

const WORDS = [
  "résumé",
  "resume",
  "Resume",
  "RESUME",
  "résume",
  "cote",
  "côte",
  "coté",
  "côté",
  "Äpfel",
  "Apfel",
  "apfel",
  "Zebra",
  "zebra",
  "Österreich",
  "Ostern",
  "Ångström",
  "angst",
  "Ä",
  "Z",
  "ä",
  "a",
  "item 10",
  "item 2",
  "item 1",
  "item-3",
  "item3",
  "co-op",
  "coop",
  "co op",
  "ch",
  "cz",
  "ll",
  "lz",
  "ñ",
  "nz",
  "日本",
  "中国",
  "東京",
  "あ",
  "ア",
  "か",
  "عربي",
  "عرب",
  "עברית",
  "אבג",
  "हिंदी",
  "अ",
  "",
  " ",
  "1",
  "10",
  "9",
  "A1",
  "a1",
];

export const collatorSort = query(() =>
  each(
    [
      "en-US",
      "de-DE",
      "de-u-co-phonebk",
      "fr-FR",
      "sv",
      "es",
      "es-u-co-trad",
      "ja-JP",
      "zh-Hans-CN",
      "ar-EG",
      "he-IL",
      "hi-IN",
      "da",
      "fr-CA",
      "cs",
    ].map((locale) => () => [...WORDS].sort(new Intl.Collator(locale).compare)),
  ),
);

export const collatorOptions = query(() =>
  each(
    [
      { sensitivity: "base" },
      { sensitivity: "accent" },
      { sensitivity: "case" },
      { sensitivity: "variant" },
      { numeric: true },
      { caseFirst: "upper" },
      { caseFirst: "lower" },
      { ignorePunctuation: true },
      { usage: "search" },
      { usage: "search", sensitivity: "base" },
    ].map((options) => () => {
      const collator = new Intl.Collator("en", options as Intl.CollatorOptions);
      const pairs: Array<[string, string]> = [
        ["a", "A"],
        ["a", "á"],
        ["a", "b"],
        ["résumé", "resume"],
        ["Resume", "resume"],
        ["item 2", "item 10"],
        ["co-op", "coop"],
        ["co op", "coop"],
        ["ß", "ss"],
        ["æ", "ae"],
        ["é", "é"],
        ["", "a"],
        ["a", "a"],
      ];
      return [[...WORDS].sort(collator.compare), pairs.map(([x, y]) => collator.compare(x, y))];
    }),
  ),
);

export const localeCompare = query(() =>
  each([
    () => "a".localeCompare("B"),
    () => "B".localeCompare("a"),
    () => "a".localeCompare("a"),
    () => "ä".localeCompare("z", "de"),
    () => "ä".localeCompare("z", "sv"),
    () => "a".localeCompare("á", undefined, { sensitivity: "base" }),
    () => "2".localeCompare("10", undefined, { numeric: true }),
    () => "2".localeCompare("10"),
    () => "réservé".localeCompare("RESERVE", "fr", { sensitivity: "accent" }),
    () => ["z", "a", "Z", "ä", "A"].sort((x, y) => x.localeCompare(y)),
    () => ["z", "a", "Z", "ä", "A"].sort((x, y) => x.localeCompare(y, "sv")),
    () => Reflect.apply(String.prototype.localeCompare, "a", []),
    () => Reflect.apply(String.prototype.localeCompare, "undefined", []),
    () => String.prototype.localeCompare.call(null, "a"),
    () => String.prototype.localeCompare.call(12, "2"),
    () => "a".localeCompare("b", "xx-invalid-"),
    () => "a".localeCompare("b", "en", { sensitivity: "none" } as never),
    () => [String.prototype.localeCompare.name, String.prototype.localeCompare.length],
  ]),
);
