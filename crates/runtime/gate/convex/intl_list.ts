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
  "ko-KR",
  "ru-RU",
  "th-TH",
  "es-ES",
];
const LISTS = [[], ["a"], ["a", "b"], ["a", "b", "c"], ["one", "two", "three", "four", "five"]];

export const formats = query(() =>
  each(
    LOCALES.flatMap((locale) =>
      (["conjunction", "disjunction", "unit"] as const).flatMap((type) =>
        (["long", "short", "narrow"] as const).map((style) => () => {
          const f = new Intl.ListFormat(locale, { type, style });
          return LISTS.map((list) => f.format(list));
        }),
      ),
    ),
  ),
);

export const parts = query(() =>
  each([
    () => new Intl.ListFormat("en").formatToParts(["a", "b", "c"]),
    () => new Intl.ListFormat("ja", { type: "disjunction" }).formatToParts(["x", "y"]),
    () =>
      new Intl.ListFormat("ar", { type: "unit", style: "narrow" }).formatToParts(["١", "٢", "٣"]),
    () => new Intl.ListFormat("en").formatToParts([]),
    () => new Intl.ListFormat("en").formatToParts(["solo"]),
  ]),
);

export const contextual = query(() =>
  each([
    () => new Intl.ListFormat("es").format(["agua", "hielo"]),
    () => new Intl.ListFormat("es").format(["agua", "Iglesia"]),
    () => new Intl.ListFormat("es").format(["agua", "hierro"]),
    () => new Intl.ListFormat("es").format(["agua", "hiato"]),
    () => new Intl.ListFormat("es", { type: "disjunction" }).format(["siete", "ocho"]),
    () => new Intl.ListFormat("es", { type: "disjunction" }).format(["siete", "8"]),
    () => new Intl.ListFormat("es", { type: "disjunction" }).format(["diez", "11"]),
    () => new Intl.ListFormat("es", { type: "disjunction" }).format(["diez", "11 mil"]),
    () => new Intl.ListFormat("es", { type: "disjunction" }).format(["diez", "110"]),
    () => new Intl.ListFormat("es", { type: "disjunction" }).format(["uno", "hora"]),
    () => new Intl.ListFormat("es-419").format(["a", "b", "inti"]),
    () => new Intl.ListFormat("he").format(["אבא", "אמא"]),
    () => new Intl.ListFormat("he").format(["אבא", "Dad"]),
    () => new Intl.ListFormat("he").format(["אבא", "1"]),
  ]),
);

export const resolved = query(() =>
  each([
    () => new Intl.ListFormat().resolvedOptions(),
    () =>
      new Intl.ListFormat("de-CH-u-co-phonebk", { type: "unit", style: "short" }).resolvedOptions(),
    () => new Intl.ListFormat(["xx", "fr-CA"]).resolvedOptions(),
    () => new Intl.ListFormat("zh-Hant-TW").resolvedOptions(),
    () => Intl.ListFormat.supportedLocalesOf(["en", "fr-FR", "xx", "zh-Hant"]),
    () => Object.getOwnPropertyNames(Intl.ListFormat.prototype),
    () => [
      Intl.ListFormat.length,
      Intl.ListFormat.prototype.format.length,
      Intl.ListFormat.prototype.formatToParts.length,
    ],
    () => Object.prototype.toString.call(new Intl.ListFormat()),
  ]),
);

export const errors = query(() =>
  each([
    () => new Intl.ListFormat("en", { type: "and" as "unit" }),
    () => new Intl.ListFormat("en", { style: "tiny" as "long" }),
    () => new Intl.ListFormat("en", "x" as unknown as object),
    () => new Intl.ListFormat("en", null as unknown as object),
    () => (Intl.ListFormat as unknown as () => unknown)(),
    () => new Intl.ListFormat("en").format(["a", 1] as unknown as string[]),
    () => new Intl.ListFormat("en").format(5 as unknown as string[]),
    () => new Intl.ListFormat("en").format(null as unknown as string[]),
    () => new Intl.ListFormat("en").format(undefined as never),
    () => new Intl.ListFormat("en").format("abc" as unknown as string[]),
    () => new Intl.ListFormat("en").format(new Set(["x", "y"])),
    () => Intl.ListFormat.prototype.format.call({}, []),
    () => Intl.ListFormat.prototype.resolvedOptions.call(new Intl.NumberFormat()),
    () => new Intl.ListFormat("en").format([{ toString: () => "a" }] as unknown as string[]),
  ]),
);
