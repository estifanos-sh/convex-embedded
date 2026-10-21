import { Builtins } from "./builtins";
import { Digits } from "./digits";
import { type Icu, Service } from "./icu";
import { NumberFormat } from "./number";
import { Options } from "./options";

/** `Intl.PluralRules` as V8 builds it (`src/objects/js-plural-rules.cc`). */
export class PluralRules {
  readonly #icu: Icu;
  readonly #index: number;
  readonly #head: Record<string, unknown>;
  readonly #categories: string[];
  readonly #tail: Record<string, unknown>;

  constructor(icu: Icu, locales?: unknown, options?: unknown) {
    this.#icu = icu;
    const method = "Intl.PluralRules";
    const requested = icu.locales(locales);
    const read = Options.coerce(options, method);
    read.string("localeMatcher", ["best fit", "lookup"], "best fit");
    const type = read.string("type", ["cardinal", "ordinal"], "cardinal");
    const notation = read.string(
      "notation",
      ["standard", "scientific", "engineering", "compact"],
      "standard",
    );
    const compactDisplay = read.string("compactDisplay", ["short", "long"], "short");
    const resolved = icu.resolve(Service.Plural, requested, []);
    const digits = Digits.read(read, 0, 3, notation === "compact");
    const spec = [
      `notation=${notation};compactDisplay=${compactDisplay};useGrouping=false`,
      Digits.spec(digits),
    ].join(";");
    const [index, ...categories] = icu.natives.plurals(resolved.base, type === "ordinal", spec);
    this.#index = index;
    const head: Record<string, unknown> = { locale: resolved.base, type, notation };
    if (notation === "compact") head.compactDisplay = compactDisplay;
    Digits.resolved(digits, head, false);
    this.#head = head;
    this.#categories = categories;
    const tail: Record<string, unknown> = {};
    NumberFormat.rounding(digits, tail);
    this.#tail = tail;
  }

  private static receive(value: unknown, method: string): PluralRules {
    if (typeof value === "object" && value !== null && #index in value) return value;
    throw Builtins.incompatible(`Intl.PluralRules.prototype.${method}`, value);
  }

  /** ECMA-262's `ToNumber`, which refuses a `BigInt` and a `Symbol`. */
  static number(value: unknown): number {
    if (typeof value === "bigint") throw new TypeError("Cannot convert a BigInt value to a number");
    if (typeof value === "symbol") throw new TypeError("Cannot convert a Symbol value to a number");
    return Number(value);
  }

  resolvedOptions(): Record<string, unknown> {
    const self = PluralRules.receive(this, "resolvedOptions");
    return { ...self.#head, pluralCategories: [...self.#categories], ...self.#tail };
  }

  select(value: unknown): string {
    const self = PluralRules.receive(this, "select");
    return self.#icu.natives.select(self.#index, PluralRules.number(value));
  }

  selectRange(start: unknown, end: unknown): string {
    const self = PluralRules.receive(this, "selectRange");
    if (start === undefined) throw new TypeError("Invalid startRange : undefined");
    if (end === undefined) throw new TypeError("Invalid endRange : undefined");
    const x = PluralRules.number(start);
    const y = PluralRules.number(end);
    if (Number.isNaN(x)) throw new RangeError("Invalid startRange : NaN");
    if (Number.isNaN(y)) throw new RangeError("Invalid endRange : NaN");
    return self.#icu.natives.selectRange(self.#index, x, y);
  }
}
