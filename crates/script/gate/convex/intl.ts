// `Intl`'s locales, answered as Convex's V8 answers them with its ICU data.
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

export const canonicalLocales = query(() =>
  each(TAGS.map((tag) => () => Intl.getCanonicalLocales(tag))),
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
    ["NumberFormat", "PluralRules"].flatMap((name) => [
      () => I[name].supportedLocalesOf([...REQUESTED, ...ODD]),
      () => I[name].supportedLocalesOf("de-AT", { localeMatcher: "lookup" }),
      () => I[name].supportedLocalesOf("de", { localeMatcher: "fit" }),
    ]),
  ),
);
