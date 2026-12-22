import { Builtins } from "./builtins";
import { Icu, Service } from "./icu";
import { NumberFormat } from "./number";
import { Options } from "./options";
import type { Located } from "../../../../../../docs/spec/runtime/shim.yaml";

/** {@link Located} */
export interface RelativePart {
  type: string;
  value: string;
  unit?: string;
}

const STYLES = ["long", "short", "narrow"] as const;
const UNITS = ["second", "minute", "hour", "day", "week", "month", "quarter", "year"];

/** {@link Located} */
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
    const { locale, tag } = icu.numbered(read, Service.Date, requested);
    this.#locale = locale;
    this.#style = read.string("style", STYLES, "long");
    this.#numeric = read.string("numeric", ["always", "auto"], "always");
    this.#index = icu.natives.relative(tag, STYLES.indexOf(this.#style));
    this.#numberingSystem = icu.natives.numbering(tag);
  }

  /** {@link Located} */
  static receive(value: unknown, method: string): RelativeTimeFormat {
    if (typeof value === "object" && value !== null && #index in value) return value;
    throw Builtins.incompatible(method, value);
  }

  /** {@link Located} */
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
