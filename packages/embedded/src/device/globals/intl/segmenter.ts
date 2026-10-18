import { Builtins } from "./builtins";
import { Icu, Service } from "./icu";
import { Options } from "./options";
import { Segments } from "./segments";

const GRANULARITIES = ["grapheme", "word", "sentence"] as const;

/** A segmenter's granularity. */
export type Granularity = (typeof GRANULARITIES)[number];

/**
 * `Intl.Segmenter` as V8 builds it (`src/objects/js-segmenter.cc`): its options read in V8's
 * order, and strings segmented by ICU4C's break iterators.
 */
export class Segmenter {
  readonly #icu: Icu;
  readonly #index: number;
  readonly #locale: string;
  readonly #granularity: Granularity;

  constructor(icu: Icu, locales?: unknown, options?: unknown) {
    this.#icu = icu;
    const method = "Intl.Segmenter";
    const requested = icu.locales(locales);
    const read = Options.object(options, method);
    read.string("localeMatcher", ["best fit", "lookup"], "best fit");
    this.#locale = icu.resolve(Service.Segmenter, requested, []).base;
    this.#granularity = read.string("granularity", GRANULARITIES, "grapheme");
    this.#index = icu.natives.segmenter(this.#locale, GRANULARITIES.indexOf(this.#granularity));
  }

  /** `value` when it is a segmenter, else V8's `TypeError` for `method`. */
  static receive(value: unknown, method: string): Segmenter {
    if (typeof value === "object" && value !== null && #granularity in value) return value;
    throw Builtins.incompatible(method, value);
  }

  resolvedOptions(): Record<string, unknown> {
    const self = Segmenter.receive(this, "Intl.Segmenter.prototype.resolvedOptions");
    return { locale: self.#locale, granularity: self.#granularity };
  }

  segment(string: unknown): Segments {
    const self = Segmenter.receive(this, "Intl.Segmenter.prototype.segment");
    const text = Options.toText(string);
    const units = new Uint16Array(text.length);
    for (let at = 0; at < text.length; at += 1) units[at] = text.charCodeAt(at);
    const flat = self.#icu.natives.segments(self.#index, units);
    return Segments.made(text, flat, self.#granularity === "word");
  }
}
