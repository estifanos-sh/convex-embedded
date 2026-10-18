import type { Globals } from "./globals";
import { Builtins } from "./intl/builtins";
import { Caller, Icu, Service } from "./intl/icu";
import { NumberFormat } from "./intl/number";
import { PluralRules } from "./intl/plural";

/**
 * `Intl` and the language's locale-sensitive methods, as Convex's V8 defines them with its ICU
 * data and `TZ=UTC` (its default locale `en-US`), computed by `__native.intl` with ICU4C. Each
 * constructor is a class under `intl/`, made with the shared `Icu` (the natives and the locale
 * half of ECMA-402) as its first argument.
 */
export class Locales {
  readonly icu: Icu;
  #number: NumberFormat | undefined;

  constructor(readonly globals: Globals) {
    this.icu = new Icu(globals.engine.natives.intl, () => undefined);
  }

  install(): void {
    const icu = this.icu;
    const intl = {};
    Builtins.method(
      intl,
      "getCanonicalLocales",
      Builtins.named((locales: unknown) => icu.locales(locales), "getCanonicalLocales", 1),
    );
    this.service(intl, NumberFormat, "NumberFormat", Service.Number, 0, true);
    this.service(intl, PluralRules, "PluralRules", Service.Plural, 0, false);
    Builtins.tag(intl, "Intl");
    Builtins.method(globalThis, "Intl", intl);
    this.numbers();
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
}
