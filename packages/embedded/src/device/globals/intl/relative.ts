import { Builtins } from "./builtins";
import { Icu, Service } from "./icu";
import { NumberFormat } from "./number";
import { Options } from "./options";

/** A part of a formatted relative time. */
export interface RelativePart {
  type: string;
  value: string;
  unit?: string;
}

const STYLES = ["long", "short", "narrow"] as const;
const UNITS = ["second", "minute", "hour", "day", "week", "month", "quarter", "year"];

/**
 * `Intl.RelativeTimeFormat` as V8 builds it (`src/objects/js-relative-time-format.cc`): its
 * options read in V8's order, and times written by ICU4C's `RelativeDateTimeFormatter`, the
 * named offsets of `numeric: "auto"` or the number in its plural category's pattern.
 */
export class RelativeTimeFormat {
  readonly #icu: Icu;
  readonly #index: number;
  readonly #locale: string;
  readonly #style: (typeof STYLES)[number];
  readonly #numeric: "always" | "auto";
  readonly #numberingSystem: string;

  constructor(icu: Icu, locales?: unknown, options?: unknown) {
    this.#icu = icu;
    const method = "Intl.RelativeTimeFormat";
    const requested = icu.locales(locales);
    const read = Options.coerce(options, method);
    read.string("localeMatcher", ["best fit", "lookup"], "best fit");
    const numbering = read.text("numberingSystem");
    if (numbering !== undefined && !Options.alphanumeric(numbering)) {
      throw new RangeError(`Invalid numberingSystem : ${numbering}`);
    }
    const resolved = icu.resolve(Service.Date, requested, ["nu"]);
    const valid = numbering !== undefined && icu.natives.valid("nu", numbering, resolved.base);
    const nu = resolved.keywords.get("nu");
    if (valid && nu !== undefined && nu !== numbering) resolved.keywords.delete("nu");
    this.#locale = Icu.format(resolved);
    const data = new Map(resolved.keywords);
    if (valid) data.set("nu", numbering);
    this.#style = read.string("style", STYLES, "long");
    this.#numeric = read.string("numeric", ["always", "auto"], "always");
    const tag = Icu.format({ base: resolved.base, keywords: data });
    this.#index = icu.natives.relative(tag, STYLES.indexOf(this.#style));
    this.#numberingSystem = icu.natives.numbering(tag);
  }

  /** `value` when it is a relative time format, else V8's `TypeError` for `method`. */
  static receive(value: unknown, method: string): RelativeTimeFormat {
    if (typeof value === "object" && value !== null && #index in value) return value;
    throw Builtins.incompatible(method, value);
  }

  /** `RelativeDateTimeFormatter::formatToValue` (or `formatNumericToValue`), as parts. */
  static parts(
    self: RelativeTimeFormat,
    value: unknown,
    unit: unknown,
    method: string,
  ): RelativePart[] {
    const number = NumberFormat.number(value);
    const name = Options.toText(unit);
    if (!Number.isFinite(number))
      throw new RangeError(`Value need to be finite number for ${method}()`);
    const singular = name.endsWith("s") ? name.slice(0, -1) : name;
    const index = UNITS.indexOf(singular);
    if (index < 0) {
      throw new RangeError(`Invalid unit argument for ${method}() '${name}'`);
    }
    const flat = self.#icu.natives.formatRelative(
      self.#index,
      number,
      index,
      self.#numeric === "auto",
    );
    const out: RelativePart[] = [];
    for (let at = 0; at + 2 < flat.length; at += 3) {
      const part: RelativePart = { type: flat[at] ?? "", value: flat[at + 1] ?? "" };
      const unit = flat[at + 2] ?? "";
      if (unit !== "") part.unit = unit;
      out.push(part);
    }
    return out;
  }

  resolvedOptions(): Record<string, unknown> {
    const self = RelativeTimeFormat.receive(
      this,
      "Intl.RelativeTimeFormat.prototype.resolvedOptions",
    );
    return {
      locale: self.#locale,
      style: self.#style,
      numeric: self.#numeric,
      numberingSystem: self.#numberingSystem,
    };
  }

  format(value: unknown, unit: unknown): string {
    const method = "Intl.RelativeTimeFormat.prototype.format";
    const self = RelativeTimeFormat.receive(this, method);
    return RelativeTimeFormat.parts(self, value, unit, method)
      .map((part) => part.value)
      .join("");
  }

  formatToParts(value: unknown, unit: unknown): RelativePart[] {
    const method = "Intl.RelativeTimeFormat.prototype.formatToParts";
    const self = RelativeTimeFormat.receive(this, method);
    return RelativeTimeFormat.parts(self, value, unit, method);
  }
}
