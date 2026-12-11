// docs/spec/runtime/intl.yaml, Data; docs/spec/runtime/engine.yaml, Gate
import { each, query } from "./lib.ts";

const TEXTS = [
  "Hello, world! How are you? I'm fine.",
  'The quick ("brown") fox can\'t jump 32.3 feet, right?',
  "é 👨‍👩‍👧‍👦 🇺🇸 ﷽ नमस्ते क्षत्रिय",
  "今日は良い天気ですね。明日も晴れるでしょう。",
  "我们今天去北京大学学习中文。你好吗？",
  "สวัสดีครับ วันนี้อากาศดีมาก",
  "안녕하세요. 반갑습니다!",
  "مرحبا بالعالم. كيف حالك؟",
  "שלום עולם! מה שלומך?",
  "Mr. Smith went to Washington D.C. on Jan. 5th. He left.",
  "Ελληνικά; Ναι.",
  "a\ud800b\udc00c",
  "",
  "123 456,789 3.14 $100 50% #tag @user email@example.com https://example.com/path?q=1",
];

const split = (locale: string, granularity: "grapheme" | "word" | "sentence", text: string) =>
  [...new Intl.Segmenter(locale, { granularity }).segment(text)].map((s) =>
    granularity === "word" ? [s.segment, s.index, s.isWordLike] : [s.segment, s.index],
  );

export const graphemes = query(() =>
  each(TEXTS.map((text) => () => split("en", "grapheme", text))),
);
export const words = query(() => each(TEXTS.map((text) => () => split("en", "word", text))));
export const sentences = query(() =>
  each(TEXTS.map((text) => () => split("en", "sentence", text))),
);
export const localized = query(() =>
  each([
    () => split("ja", "word", TEXTS[3] ?? ""),
    () => split("zh", "word", TEXTS[4] ?? ""),
    () => split("th", "word", TEXTS[5] ?? ""),
    () => split("el", "sentence", TEXTS[10] ?? ""),
    () => split("de", "sentence", "Das ist z.B. ein Test. Ja."),
    () => split("fi", "word", "Hello:world a:b"),
    () => split("sv", "word", "Hello:world a:b"),
  ]),
);

export const objects = query(() =>
  each([
    () => {
      const s = new Intl.Segmenter("en", { granularity: "word" }).segment("Hello world");
      return [
        s.containing(0),
        s.containing(5),
        s.containing(7),
        s.containing(-1),
        s.containing(11),
        s.containing(1.9),
        s.containing("3" as unknown as number),
        s.containing(),
      ];
    },
    () => {
      const s = new Intl.Segmenter("en").segment("a👍b");
      return [s.containing(1), s.containing(2), s.containing(3)];
    },
    () => {
      const segments = new Intl.Segmenter().segment("ab");
      const proto = Object.getPrototypeOf(segments);
      const iterator = segments[Symbol.iterator]();
      const iproto = Object.getPrototypeOf(iterator);
      return [
        Object.getOwnPropertyNames(segments),
        Object.getOwnPropertyNames(proto),
        Reflect.ownKeys(proto).map(String),
        typeof proto.constructor,
        Object.prototype.toString.call(segments),
        Object.prototype.toString.call(iterator),
        Object.getOwnPropertyNames(iproto),
        Object.getPrototypeOf(iproto) ===
          Object.getPrototypeOf(Object.getPrototypeOf([][Symbol.iterator]())),
        iterator.next(),
        iterator.next(),
        iterator.next(),
        proto[Symbol.iterator].name,
        proto.containing.length,
        Object.keys(segments.containing(0) ?? {}),
      ];
    },
    () => new Intl.Segmenter("en", { granularity: "word" }).resolvedOptions(),
    () => new Intl.Segmenter("xx-YY").resolvedOptions(),
    () => new Intl.Segmenter("az-Cyrl").resolvedOptions(),
    () => Intl.Segmenter.supportedLocalesOf(["en", "xx", "ha-NE", "yue"]),
    () => Object.getOwnPropertyNames(Intl.Segmenter.prototype),
    () => [Intl.Segmenter.length, Intl.Segmenter.prototype.segment.length],
  ]),
);

export const errors = query(() =>
  each([
    () => new Intl.Segmenter("en", { granularity: "line" as "word" }),
    () => new Intl.Segmenter("en", "x" as unknown as Intl.SegmenterOptions),
    () => (Intl.Segmenter as unknown as () => unknown)(),
    () => Intl.Segmenter.prototype.segment.call({}, "a"),
    () => new Intl.Segmenter().segment(Symbol() as unknown as string),
    () => new Intl.Segmenter().segment(undefined as unknown as string).containing(0),
    () => [...new Intl.Segmenter().segment(12345 as unknown as string)].map((s) => s.segment),
    () => {
      const p = Object.getPrototypeOf(new Intl.Segmenter().segment("a"));
      return p.containing.call({}, 0);
    },
    () => {
      const i = new Intl.Segmenter().segment("a")[Symbol.iterator]();
      return Object.getPrototypeOf(i).next.call({});
    },
  ]),
);
