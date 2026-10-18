import { Builtins } from "./builtins";
import { Icu, Service } from "./icu";
import { Options } from "./options";

/** A part of a formatted list. */
export interface ListPart {
  type: string;
  value: string;
}

const TYPES = ["conjunction", "disjunction", "unit"] as const;
const STYLES = ["long", "short", "narrow"] as const;

/**
 * `Intl.ListFormat` as V8 builds it (`src/objects/js-list-format.cc`): its options read in V8's
 * order, and lists joined by ICU4C's `ListFormatter`.
 */
export class ListFormat {
  readonly #icu: Icu;
  readonly #index: number;
  readonly #locale: string;
  readonly #type: (typeof TYPES)[number];
  readonly #style: (typeof STYLES)[number];

  constructor(icu: Icu, locales?: unknown, options?: unknown) {
    this.#icu = icu;
    const requested = icu.locales(locales);
    const read = Options.object(options, "Intl.ListFormat");
    read.string("localeMatcher", ["best fit", "lookup"], "best fit");
    const resolved = icu.resolve(Service.List, requested, []);
    this.#locale = resolved.base;
    this.#type = read.string("type", TYPES, "conjunction");
    this.#style = read.string("style", STYLES, "long");
    this.#index = icu.natives.list(
      resolved.base,
      TYPES.indexOf(this.#type),
      STYLES.indexOf(this.#style),
    );
  }

  /** `value` when it is a list format, else V8's `TypeError` for `method`. */
  static receive(value: unknown, method: string): ListFormat {
    if (typeof value === "object" && value !== null && #index in value) return value;
    throw Builtins.incompatible(method, value);
  }

  /** ECMA-402's `StringListFromIterable`. */
  static strings(iterable: unknown): string[] {
    if (iterable === undefined) return [];
    const out: string[] = [];
    const method: unknown =
      iterable === null ? undefined : Reflect.get(Object(iterable), Symbol.iterator);
    if (typeof method !== "function") {
      throw new TypeError(
        `${Builtins.site(iterable)} is not iterable (cannot read property Symbol(Symbol.iterator))`,
      );
    }
    const iterator: unknown = Reflect.apply(method, iterable, []);
    if ((typeof iterator !== "object" || iterator === null) && typeof iterator !== "function") {
      throw new TypeError("Result of the Symbol.iterator method is not an object");
    }
    const next: unknown = Reflect.get(iterator, "next");
    for (;;) {
      if (typeof next !== "function")
        throw new TypeError(`${Builtins.receiver(next)} is not a function`);
      const step: unknown = Reflect.apply(next, iterator, []);
      if ((typeof step !== "object" || step === null) && typeof step !== "function") {
        throw new TypeError(`Iterator result ${Builtins.receiver(step)} is not an object`);
      }
      if (Reflect.get(step, "done")) return out;
      const value: unknown = Reflect.get(step, "value");
      if (typeof value !== "string") {
        const close: unknown = Reflect.get(iterator, "return");
        if (typeof close === "function") Reflect.apply(close, iterator, []);
        throw new TypeError(`Iterable yielded ${Builtins.receiver(value)} which is not a string`);
      }
      out.push(value);
    }
  }

  /** ICU4C's `ListFormatter::formatStringsToValue`, as parts. */
  static parts(format: ListFormat, items: string[]): ListPart[] {
    const flat = items.length === 0 ? [] : format.#icu.natives.formatList(format.#index, items);
    const out: ListPart[] = [];
    for (let at = 0; at + 1 < flat.length; at += 2) {
      out.push({ type: flat[at] ?? "", value: flat[at + 1] ?? "" });
    }
    return out;
  }

  resolvedOptions(): Record<string, unknown> {
    const self = ListFormat.receive(this, "Intl.ListFormat.prototype.resolvedOptions");
    return { locale: self.#locale, type: self.#type, style: self.#style };
  }

  format(list: unknown): string {
    const self = ListFormat.receive(this, "Intl.ListFormat.prototype.format");
    return ListFormat.parts(self, ListFormat.strings(list))
      .map((part) => part.value)
      .join("");
  }

  formatToParts(list: unknown): ListPart[] {
    const self = ListFormat.receive(this, "Intl.ListFormat.prototype.formatToParts");
    return ListFormat.parts(self, ListFormat.strings(list));
  }
}
