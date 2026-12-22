import type { IntlNatives } from "./natives";
import { Options } from "./options";
import type { Located } from "../../../../../../docs/spec/runtime/shim.yaml";

/** {@link Located} */
export const enum Service {
  Collator = "collator",
  Number = "number",
  Date = "date",
  Plural = "plural",
  List = "list",
  Segmenter = "segmenter",
}

/** {@link Located} */
export interface Resolved {
  base: string;
  keywords: Map<string, string>;
}

/** {@link Located} */
export class Caller {
  constructor(
    readonly icu: Icu,
    readonly method: string,
  ) {}

  static of(context: Icu | Caller, method: string): Caller {
    return context instanceof Caller ? context : new Caller(context, method);
  }
}

/** {@link Located} */
export const DEFAULT_LOCALE = "en-US";

/** {@link Located} */
export class Icu {
  constructor(
    readonly natives: IntlNatives,
    readonly tag: (value: unknown) => string | undefined,
  ) {}

  /** {@link Located} */
  canonical(tag: string): string {
    if (!Icu.structural(tag)) throw new RangeError(`Invalid language tag: ${tag}`);
    if ((/^[a-z]{2}$/.test(tag) && !LEGACY.has(tag)) || tag === "fil") return tag;
    const out = this.natives.canonical(tag);
    if (out === "") throw new RangeError(`Invalid language tag: ${tag.toLowerCase()}`);
    return out;
  }

  /** {@link Located} */
  locales(value: unknown, one = false): string[] {
    if (value === undefined) return [];
    if (value === null) throw new TypeError("Cannot convert undefined or null to object");
    const own = this.tag(value);
    if (own !== undefined) return [own];
    if (typeof value === "string") return [this.canonical(value)];
    const list = Object(value);
    const length = toLength(Reflect.get(list, "length"));
    const seen: string[] = [];
    for (let at = 0; at < length; at += 1) {
      if (!(at in list)) continue;
      const item: unknown = Reflect.get(list, at);
      let tag = this.tag(item);
      if (tag === undefined) {
        if (typeof item !== "string" && (typeof item !== "object" || item === null)) {
          throw new TypeError("Language ID should be string or object.");
        }
        tag = this.canonical(String(item));
      }
      if (!seen.includes(tag)) seen.push(tag);
      if (one) return seen;
    }
    return seen;
  }

  /** {@link Located} */
  resolve(service: Service, requested: string[], relevant: string[]): Resolved {
    for (const locale of requested) {
      const { base, extension } = split(locale);
      const available = this.natives.available(service, base);
      if (available !== "")
        return { base: available, keywords: this.keywords(available, extension, relevant) };
    }
    return { base: DEFAULT_LOCALE, keywords: new Map() };
  }

  /** {@link Located} */
  numbered(
    read: Options,
    service: Service,
    requested: string[],
  ): { locale: string; tag: string; numbering: string | undefined } {
    const asked = read.text("numberingSystem");
    if (asked !== undefined && !Options.alphanumeric(asked)) {
      throw new RangeError(`Invalid numberingSystem : ${asked}`);
    }
    const resolved = this.resolve(service, requested, ["nu"]);
    const numbering =
      asked !== undefined && this.natives.valid("nu", asked, resolved.base) ? asked : undefined;
    const nu = resolved.keywords.get("nu");
    if (numbering !== undefined && nu !== undefined && nu !== numbering)
      resolved.keywords.delete("nu");
    const locale = Icu.format(resolved);
    const keywords = new Map(resolved.keywords);
    if (numbering !== undefined) keywords.set("nu", numbering);
    return { locale, tag: Icu.format({ base: resolved.base, keywords }), numbering };
  }

  private keywords(base: string, extension: string, relevant: string[]): Map<string, string> {
    const out = new Map<string, string>();
    const subtags = extension === "" ? [] : extension.split("-");
    let at = 0;
    while (at < subtags.length && (subtags[at] ?? "").length !== 2) at += 1;
    while (at < subtags.length) {
      const key = subtags[at] ?? "";
      const values: string[] = [];
      at += 1;
      while (at < subtags.length && (subtags[at] ?? "").length !== 2) {
        values.push(subtags[at] ?? "");
        at += 1;
      }
      const value = values.length === 0 ? "true" : values.join("-");
      if (relevant.includes(key) && !out.has(key) && this.valid(base, key, value))
        out.set(key, value);
    }
    return out;
  }

  /** {@link Located} */
  valid(base: string, key: string, value: string): boolean {
    switch (key) {
      case "hc":
        return value === "h11" || value === "h12" || value === "h23" || value === "h24";
      case "lb":
        return value === "strict" || value === "normal" || value === "loose";
      case "kn":
        return value === "true" || value === "false";
      case "kf":
        return value === "upper" || value === "lower" || value === "false";
      default:
        return this.natives.valid(key, value, base);
    }
  }

  /** {@link Located} */
  supported(service: Service, locales: unknown, options: unknown, method: string): string[] {
    const requested = this.locales(locales);
    new Options(Options.coerce(options, method).object, method).string(
      "localeMatcher",
      ["best fit", "lookup"],
      "best fit",
    );
    return requested.filter((locale) => this.natives.available(service, split(locale).base) !== "");
  }

  /** {@link Located} */
  static structural(tag: string): boolean {
    return structural(tag);
  }

  /** {@link Located} */
  static format(resolved: Resolved): string {
    const keys = [...resolved.keywords.keys()].sort();
    if (keys.length === 0) return resolved.base;
    const parts = [resolved.base, "u"];
    for (const key of keys) {
      parts.push(key);
      const value = resolved.keywords.get(key);
      if (value !== undefined && value !== "true") parts.push(value);
    }
    return parts.join("-");
  }
}

/** {@link Located} */
const LEGACY = new Set(["in", "iw", "ji", "jw", "mo", "sh", "tl", "no"]);

/** {@link Located} */
function split(tag: string): { base: string; extension: string } {
  const subtags = tag.split("-");
  let at = 1;
  while (at < subtags.length && (subtags[at] ?? "").length !== 1) at += 1;
  const base = subtags.slice(0, at).join("-");
  let extension = "";
  while (at < subtags.length) {
    const singleton = subtags[at] ?? "";
    let end = at + 1;
    while (end < subtags.length && (subtags[end] ?? "").length !== 1) end += 1;
    if (singleton === "u" && extension === "") extension = subtags.slice(at + 1, end).join("-");
    if (singleton === "x") break;
    at = end;
  }
  return { base, extension };
}

/** {@link Located} */
function structural(tag: string): boolean {
  if (tag === "") return false;
  const subtags = tag.split("-");
  const first = subtags[0] ?? "";
  if (!/^(?:[a-zA-Z]{2,3}|[a-zA-Z]{5,8})$/.test(first)) return false;
  if (subtags.length === 1) return true;
  let at = 1;
  if (/^[0-9a-zA-Z]$/.test(subtags[at] ?? "")) return true;
  if (/^[a-zA-Z]{4}$/.test(subtags[at] ?? "")) {
    at += 1;
    if (at === subtags.length) return true;
  }
  if (/^(?:[a-zA-Z]{2}|[0-9]{3})$/.test(subtags[at] ?? "")) at += 1;
  while (at < subtags.length) {
    const subtag = subtags[at] ?? "";
    if (/^[0-9a-zA-Z]$/.test(subtag)) return true;
    if (!/^(?:[0-9a-zA-Z]{5,8}|[0-9][0-9a-zA-Z]{3})$/.test(subtag)) return false;
    at += 1;
  }
  return true;
}

function toLength(value: unknown): number {
  const number = Math.trunc(Number(value));
  if (!(number > 0)) return 0;
  return Math.min(number, 2 ** 32 - 1);
}
