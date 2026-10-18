import type { Globals } from "./globals";
import { Builtins } from "./intl/builtins";
import { Collator } from "./intl/collator";
import { DateTimeFormat, type DateDefaults, type DateRequired } from "./intl/datetime";
import { DurationFormat } from "./intl/duration";
import { Caller, Icu, Service } from "./intl/icu";
import { ListFormat } from "./intl/list";
import { Locale } from "./intl/locale";
import { DisplayNames } from "./intl/names";
import { NumberFormat } from "./intl/number";
import { PluralRules } from "./intl/plural";
import { RelativeTimeFormat } from "./intl/relative";
import { SegmentIterator } from "./intl/segment-iterator";
import { Segmenter } from "./intl/segmenter";
import { Segments } from "./intl/segments";

/**
 * `Intl` and every locale-sensitive method of the language, as Convex's V8 defines them with its
 * full ICU data and `TZ=UTC` (its default locale `en-US`, its default time zone `UTC`), computed
 * by `__native.intl` with ICU4C. Each constructor is a class under `intl/`, made with the shared
 * `Icu` (the natives and the locale half of ECMA-402) as its first argument.
 */
export class Locales {
  readonly icu: Icu;
  #collator: Collator | undefined;
  #number: NumberFormat | undefined;
  readonly #dates = new Map<string, DateTimeFormat>();

  constructor(readonly globals: Globals) {
    this.icu = new Icu(globals.engine.natives.intl, (value) => Locale.tag(value));
  }

  install(): void {
    const icu = this.icu;
    const intl = {};
    Builtins.method(
      intl,
      "getCanonicalLocales",
      Builtins.named((locales: unknown) => icu.locales(locales), "getCanonicalLocales", 1),
    );
    Builtins.method(
      intl,
      "supportedValuesOf",
      Builtins.named(
        (key: unknown) => {
          const text = String(key);
          const values = icu.natives.values(text);
          if (values === null) throw new RangeError(`Invalid key : ${text}`);
          return values;
        },
        "supportedValuesOf",
        1,
      ),
    );
    this.service(intl, DateTimeFormat, "DateTimeFormat", Service.Date, 0, true);
    this.service(intl, NumberFormat, "NumberFormat", Service.Number, 0, true);
    this.service(intl, Collator, "Collator", Service.Collator, 0, true);
    this.service(intl, PluralRules, "PluralRules", Service.Plural, 0, false);
    this.service(intl, RelativeTimeFormat, "RelativeTimeFormat", Service.Date, 0, false);
    this.service(intl, ListFormat, "ListFormat", Service.List, 0, false);
    this.service(intl, Locale, "Locale", 0, 1, false);
    this.service(intl, DisplayNames, "DisplayNames", Service.Date, 2, false);
    this.service(intl, Segmenter, "Segmenter", Service.Segmenter, 0, false);
    this.segments();
    this.service(intl, DurationFormat, "DurationFormat", Service.Number, 0, false);
    Builtins.tag(intl, "Intl");
    Builtins.method(globalThis, "Intl", intl);
    this.strings();
    this.numbers();
    this.dates();
  }

  /**
   * `Date.prototype.toLocaleString`, `toLocaleDateString` and `toLocaleTimeString` (V8's
   * `ToLocaleDateTime`), a formatter kept for each locale string when no options are given.
   */
  private dates(): void {
    const icu = this.icu;
    const cache = this.#dates;
    const valueOf = Date.prototype.valueOf;
    const methods: Array<[string, DateRequired, DateDefaults]> = [
      ["toLocaleString", "any", "all"],
      ["toLocaleDateString", "date", "date"],
      ["toLocaleTimeString", "time", "time"],
    ];
    for (const [name, required, defaults] of methods) {
      const method = `Date.prototype.${name}`;
      const format = function (this: unknown, locales?: unknown, options?: unknown): string {
        const time = Locales.time(this, valueOf, method);
        if (Number.isNaN(time)) return "Invalid Date";
        const cached =
          (typeof locales === "string" || locales === undefined) && options === undefined;
        const key = `${name}|${typeof locales === "string" ? locales : ""}`;
        let formatter = cached ? cache.get(key) : undefined;
        if (formatter === undefined) {
          formatter = new DateTimeFormat({ icu, method, required, defaults }, locales, options);
          if (cached) cache.set(key, formatter);
        }
        return DateTimeFormat.text(formatter, time);
      };
      Builtins.method(Date.prototype, name, Builtins.named(format, name, 0));
    }
  }

  /** A `Date`'s time value, or V8's `TypeError` for any other receiver. */
  private static time(value: unknown, valueOf: () => number, method: string): number {
    if (typeof value !== "object" || value === null) throw Builtins.incompatible(method, value);
    try {
      return Reflect.apply(valueOf, value, []);
    } catch {
      throw Builtins.incompatible(method, value);
    }
  }

  /**
   * `%SegmentsPrototype%` and `%SegmentIteratorPrototype%`: the iterator method of segments, and
   * the iterators' prototype chain to `%IteratorPrototype%`.
   */
  private segments(): void {
    const iterator = function (this: unknown): SegmentIterator {
      return SegmentIterator.made(Segments.receive(this, "%Segments.prototype%[@@iterator]"));
    };
    Builtins.method(
      Segments.prototype,
      Symbol.iterator,
      Builtins.named(iterator, "[Symbol.iterator]", 0),
    );
    const arrays: unknown = Reflect.getPrototypeOf(
      Reflect.apply(Array.prototype[Symbol.iterator], [], []),
    );
    const base =
      typeof arrays === "object" && arrays !== null ? Reflect.getPrototypeOf(arrays) : null;
    Reflect.deleteProperty(Segments.prototype, "constructor");
    Reflect.deleteProperty(SegmentIterator.prototype, "constructor");
    Reflect.setPrototypeOf(SegmentIterator.prototype, base);
    Builtins.tag(SegmentIterator.prototype, "Segmenter String Iterator");
  }

  /** `Number.prototype.toLocaleString` and `BigInt.prototype.toLocaleString`. */
  private numbers(): void {
    const icu = this.icu;
    const owner = (): NumberFormat => {
      this.#number ??= new NumberFormat(icu);
      return this.#number;
    };
    const format = (
      value: number | bigint,
      method: string,
      locales: unknown,
      options: unknown,
    ): string => {
      const formatter =
        locales === undefined && options === undefined
          ? owner()
          : new NumberFormat(new Caller(icu, method), locales, options);
      return NumberFormat.text(formatter, typeof value === "bigint" ? value.toString() : value);
    };
    const number = function (this: unknown, locales?: unknown, options?: unknown): string {
      const value =
        typeof this === "number"
          ? this
          : this instanceof Number
            ? Number.prototype.valueOf.call(this)
            : undefined;
      if (value === undefined) {
        throw new TypeError("Number.prototype.toLocaleString requires that 'this' be a Number");
      }
      return format(value, "Number.prototype.toLocaleString", locales, options);
    };
    const bigint = function (this: unknown, locales?: unknown, options?: unknown): string {
      const value =
        typeof this === "bigint"
          ? this
          : this instanceof BigInt
            ? BigInt.prototype.valueOf.call(this)
            : undefined;
      if (value === undefined) {
        throw new TypeError("BigInt.prototype.toLocaleString requires that 'this' be a BigInt");
      }
      return format(value, "BigInt.prototype.toLocaleString", locales, options);
    };
    Builtins.method(
      Number.prototype,
      "toLocaleString",
      Builtins.named(number, "toLocaleString", 0),
    );
    Builtins.method(
      BigInt.prototype,
      "toLocaleString",
      Builtins.named(bigint, "toLocaleString", 0),
    );
  }

  /** Defines `Intl[name]` for `implementation`, with its `supportedLocalesOf` and tag. */
  private service(
    intl: object,
    implementation: new (icu: Icu, ...args: unknown[]) => object,
    name: string,
    service: Service | 0,
    length: number,
    callable: boolean,
  ): void {
    const icu = this.icu;
    const constructor = Builtins.define(implementation, icu, name, length, callable);
    if (service !== 0) {
      const method = `Intl.${name}.supportedLocalesOf`;
      Builtins.method(
        constructor,
        "supportedLocalesOf",
        Builtins.named(
          (locales: unknown, options?: unknown) => icu.supported(service, locales, options, method),
          "supportedLocalesOf",
          1,
        ),
      );
    }
    Builtins.tag(implementation.prototype, `Intl.${name}`);
    Builtins.method(intl, name, constructor);
  }

  /** `String.prototype.localeCompare` and the locale case mappings. */
  private strings(): void {
    const icu = this.icu;
    const owner = (): Collator => {
      this.#collator ??= new Collator(icu);
      return this.#collator;
    };
    const localeCompare = function (
      this: unknown,
      that: unknown,
      locales?: unknown,
      options?: unknown,
    ): number {
      if (this === undefined || this === null) {
        throw new TypeError("String.prototype.localeCompare called on null or undefined");
      }
      const left = String(this);
      const right = String(that);
      const collator =
        locales === undefined && options === undefined
          ? owner()
          : new Collator(new Caller(icu, "String.prototype.localeCompare"), locales, options);
      return Collator.order(collator, left, right);
    };
    Builtins.method(
      String.prototype,
      "localeCompare",
      Builtins.named(localeCompare, "localeCompare", 1),
    );
  }
}
