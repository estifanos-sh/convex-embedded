import { Builtins } from "./builtins";
import { Digits, type DigitSettings } from "./digits";
import { Caller, Icu, Service } from "./icu";
import { Options } from "./options";

/** A number the natives take: a `Number`, or the exact decimal string of any other. */
export type Mathematical = number | string;

/** A part of a formatted number. */
export interface NumberPart {
  type: string;
  value: string;
  source?: string;
}

/** The units ECMA-402 sanctions (`IsSanctionedSingleUnitIdentifier`). */
const UNITS = [
  "acre",
  "bit",
  "byte",
  "celsius",
  "centimeter",
  "day",
  "degree",
  "fahrenheit",
  "fluid-ounce",
  "foot",
  "gallon",
  "gigabit",
  "gigabyte",
  "gram",
  "hectare",
  "hour",
  "inch",
  "kilobit",
  "kilobyte",
  "kilogram",
  "kilometer",
  "liter",
  "megabit",
  "megabyte",
  "meter",
  "microsecond",
  "mile",
  "mile-scandinavian",
  "milliliter",
  "millimeter",
  "millisecond",
  "minute",
  "month",
  "nanosecond",
  "ounce",
  "percent",
  "petabyte",
  "pound",
  "second",
  "stone",
  "terabit",
  "terabyte",
  "week",
  "yard",
  "year",
];

/**
 * `Intl.NumberFormat` as V8 builds it (`src/objects/js-number-format.cc`): its options read in
 * V8's order with V8's texts, and its numbers formatted by `__native.intl.format`.
 */
export class NumberFormat {
  readonly #icu: Icu;
  readonly #index: number;
  readonly #resolved: Record<string, unknown>;
  #bound: ((value: unknown) => string) | undefined;

  constructor(context: Icu | Caller, locales?: unknown, options?: unknown) {
    const { icu, method } = Caller.of(context, "Intl.NumberFormat");
    this.#icu = icu;
    const requested = icu.locales(locales);
    const read = Options.coerce(options, method);
    read.string("localeMatcher", ["best fit", "lookup"], "best fit");
    const numbering = read.text("numberingSystem");
    if (numbering !== undefined && !Options.alphanumeric(numbering)) {
      throw new RangeError(`Invalid numberingSystem : ${numbering}`);
    }
    const resolved = icu.resolve(Service.Number, requested, ["nu"]);
    const valid = numbering !== undefined && icu.natives.valid("nu", numbering, resolved.base);
    const nu = resolved.keywords.get("nu");
    if (numbering !== undefined && nu !== undefined && nu !== numbering && valid)
      resolved.keywords.delete("nu");
    const locale = Icu.format(resolved);
    const style = read.string("style", ["decimal", "percent", "currency", "unit"], "decimal");
    let currency = read.text("currency");
    if (currency !== undefined && !/^[a-zA-Z]{3}$/.test(currency)) {
      throw new RangeError(`Invalid currency code : ${currency}`);
    }
    if (currency === undefined && style === "currency") {
      throw new TypeError("Currency code is required with currency style.");
    }
    const currencyDisplay = read.string(
      "currencyDisplay",
      ["code", "symbol", "name", "narrowSymbol"],
      "symbol",
    );
    const currencySign = read.string("currencySign", ["standard", "accounting"], "standard");
    const unit = read.text("unit");
    if (unit !== undefined && !NumberFormat.unit(unit)) {
      throw new RangeError(`Invalid unit argument for ${method}() '${unit}'`);
    }
    if (unit === undefined && style === "unit")
      throw new TypeError(`Invalid unit argument for ${method}() ''`);
    const unitDisplay = read.string("unitDisplay", ["short", "narrow", "long"], "short");
    currency = currency?.toUpperCase();
    const notation = read.string(
      "notation",
      ["standard", "scientific", "engineering", "compact"],
      "standard",
    );
    let mnfd = 0;
    let mxfd = style === "percent" ? 0 : 3;
    if (style === "currency" && notation === "standard") {
      mnfd = icu.natives.currencyDigits(currency ?? "");
      mxfd = mnfd;
    }
    const digits = Digits.read(read, mnfd, mxfd, notation === "compact");
    const compactDisplay = read.string("compactDisplay", ["short", "long"], "short");
    const grouping = read.either(
      "useGrouping",
      ["min2", "auto", "always"],
      "always",
      notation === "compact" ? "min2" : "auto",
    );
    const signDisplay = read.string(
      "signDisplay",
      ["auto", "never", "always", "exceptZero", "negative"],
      "auto",
    );
    const spec = [
      `numberingSystem=${valid ? numbering : ""}`,
      `style=${style}`,
      style === "currency"
        ? `currency=${currency ?? ""};currencyDisplay=${currencyDisplay};currencySign=${currencySign}`
        : "",
      style === "unit" ? `unit=${unit ?? ""};unitDisplay=${unitDisplay}` : "",
      `notation=${notation};compactDisplay=${compactDisplay}`,
      `useGrouping=${grouping === false ? "false" : grouping}`,
      `signDisplay=${signDisplay}`,
      Digits.spec(digits),
    ]
      .filter((part) => part !== "")
      .join(";");
    const [index, numberingSystem] = icu.natives.number(locale, spec);
    this.#index = index;
    const out: Record<string, unknown> = { locale, numberingSystem, style };
    if (style === "currency") {
      out.currency = currency;
      out.currencyDisplay = currencyDisplay;
      out.currencySign = currencySign;
    }
    if (style === "unit") {
      out.unit = unit;
      out.unitDisplay = unitDisplay;
    }
    Digits.resolved(digits, out, true);
    out.useGrouping = grouping;
    out.notation = notation;
    if (notation === "compact") out.compactDisplay = compactDisplay;
    out.signDisplay = signDisplay;
    NumberFormat.rounding(digits, out);
    this.#resolved = out;
  }

  /** The rounding fields `resolvedOptions` reports last. */
  static rounding(digits: DigitSettings, out: Record<string, unknown>): void {
    out.roundingIncrement = digits.roundingIncrement;
    out.roundingMode = digits.roundingMode;
    out.roundingPriority =
      digits.rounding === "more"
        ? "morePrecision"
        : digits.rounding === "less"
          ? "lessPrecision"
          : "auto";
    out.trailingZeroDisplay = digits.trailingZeroDisplay;
  }

  /** ECMA-402's `IsWellFormedUnitIdentifier`. */
  static unit(unit: string): boolean {
    if (UNITS.includes(unit)) return true;
    const at = unit.indexOf("-per-");
    if (at < 0) return false;
    return UNITS.includes(unit.slice(0, at)) && UNITS.includes(unit.slice(at + 5));
  }

  /**
   * ECMA-402's `ToIntlMathematicalValue`: a `BigInt` or a numeric string exactly, as the decimal
   * string the natives read; anything else as a `Number`.
   */
  static value(input: unknown): Mathematical {
    const primitive =
      (typeof input === "object" && input !== null) || typeof input === "function"
        ? toPrimitive(input)
        : input;
    if (typeof primitive === "symbol")
      throw new TypeError("Cannot convert a Symbol value to a number");
    if (typeof primitive === "bigint") return primitive.toString();
    if (typeof primitive === "string") return NumberFormat.parse(primitive);
    return Number(primitive);
  }

  /**
   * A string as V8 reads it (`IntlMathematicalValue::From`): its double decides `NaN` and the
   * infinities, a non-decimal literal past the safe integers is read as a `BigInt`, and any other
   * finite literal is formatted exactly.
   */
  static parse(text: string): Mathematical {
    const trimmed = text.trim();
    if (trimmed === "") return 0;
    const approximate = Number(trimmed);
    if (Number.isNaN(approximate)) return "NaN";
    if (!Number.isFinite(approximate)) return approximate < 0 ? "-Infinity" : "Infinity";
    if (/^0[xXoObB]/.test(trimmed)) {
      return approximate < Number.MAX_SAFE_INTEGER ? approximate : BigInt(trimmed).toString();
    }
    return trimmed.replace(/^\+/, "");
  }

  /** ECMA-262's `ToNumber`, V8's texts for what it refuses. */
  static number(value: unknown): number {
    const primitive =
      (typeof value === "object" && value !== null) || typeof value === "function"
        ? toPrimitive(value)
        : value;
    if (typeof primitive === "bigint")
      throw new TypeError("Cannot convert a BigInt value to a number");
    if (typeof primitive === "symbol")
      throw new TypeError("Cannot convert a Symbol value to a number");
    return Number(primitive);
  }

  /** `value` when it is a number format, else V8's `TypeError` for `method`. */
  static receive(value: unknown, method: string): NumberFormat {
    if (typeof value === "object" && value !== null && #index in value) return value;
    throw Builtins.incompatible(method, method === "UnwrapNumberFormat" ? undefined : value);
  }

  /** The parts of a number, as `formatToParts` answers them. */
  static parts(format: NumberFormat, value: Mathematical): NumberPart[] {
    const flat = format.#icu.natives.format(format.#index, value);
    const out: NumberPart[] = [];
    for (let at = 0; at + 1 < flat.length; at += 2)
      out.push({ type: flat[at] ?? "", value: flat[at + 1] ?? "" });
    return out;
  }

  /** A formatted number. */
  static text(format: NumberFormat, value: Mathematical): string {
    return format.#icu.natives
      .format(format.#index, value)
      .filter((_, at) => at % 2 === 1)
      .join("");
  }

  resolvedOptions(): Record<string, unknown> {
    return { ...NumberFormat.receive(this, "UnwrapNumberFormat").#resolved };
  }

  formatToParts(value?: unknown): NumberPart[] {
    const self = NumberFormat.receive(this, "Intl.NumberFormat.prototype.formatToParts");
    return NumberFormat.parts(self, NumberFormat.value(value));
  }

  get format(): (value: unknown) => string {
    const self = NumberFormat.receive(this, "UnwrapNumberFormat");
    if (self.#bound === undefined) {
      const bound = (value: unknown): string => NumberFormat.text(self, NumberFormat.value(value));
      self.#bound = Builtins.named(bound, "", 1);
    }
    return self.#bound;
  }

  formatRange(start: unknown, end: unknown): string {
    const self = NumberFormat.receive(this, "Intl.NumberFormat.prototype.formatRange");
    return NumberFormat.range(self, start, end)
      .map((part) => part.value)
      .join("");
  }

  formatRangeToParts(start: unknown, end: unknown): NumberPart[] {
    const self = NumberFormat.receive(this, "Intl.NumberFormat.prototype.formatRangeToParts");
    return NumberFormat.range(self, start, end);
  }

  private static range(self: NumberFormat, start: unknown, end: unknown): NumberPart[] {
    if (start === undefined) throw new TypeError("Invalid start : undefined");
    if (end === undefined) throw new TypeError("Invalid end : undefined");
    const x = NumberFormat.value(start);
    const y = NumberFormat.value(end);
    if (x === "NaN" || (typeof x === "number" && Number.isNaN(x)))
      throw new RangeError("Invalid start : NaN");
    if (y === "NaN" || (typeof y === "number" && Number.isNaN(y)))
      throw new RangeError("Invalid end : NaN");
    const flat = self.#icu.natives.range(self.#index, x, y);
    const out: NumberPart[] = [];
    for (let at = 0; at + 2 < flat.length; at += 3) {
      out.push({ type: flat[at] ?? "", value: flat[at + 1] ?? "", source: flat[at + 2] ?? "" });
    }
    return out;
  }
}

function toPrimitive(input: object): unknown {
  const exotic: unknown = Reflect.get(input, Symbol.toPrimitive);
  if (exotic !== undefined && exotic !== null) {
    if (typeof exotic !== "function")
      throw new TypeError("Cannot convert object to primitive value");
    const out: unknown = Reflect.apply(exotic, input, ["number"]);
    if ((typeof out === "object" && out !== null) || typeof out === "function") {
      throw new TypeError("Cannot convert object to primitive value");
    }
    return out;
  }
  for (const name of ["valueOf", "toString"]) {
    const method: unknown = Reflect.get(input, name);
    if (typeof method === "function") {
      const out: unknown = Reflect.apply(method, input, []);
      if ((typeof out !== "object" || out === null) && typeof out !== "function") return out;
    }
  }
  throw new TypeError("Cannot convert object to primitive value");
}
