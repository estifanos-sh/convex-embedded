import type { IntlNatives } from "./natives";
import { Options } from "./options";

/** A service whose available locales `IntlNatives.available` resolves against, by its name in the glue (`crates/icu/glue/locale.cpp`). */
export const enum Service {
  Collator = "collator",
  Number = "number",
  Date = "date",
  Plural = "plural",
  List = "list",
  Segmenter = "segmenter",
}

/** A resolved locale: its language id and the Unicode extension keywords a service kept. */
export interface Resolved {
  base: string;
  keywords: Map<string, string>;
}

/**
 * What a constructor is called with when the language makes it on an application's behalf: the
 * shared `Icu` and the method V8 names in the errors it throws (`String.prototype.localeCompare`
 * for its collator).
 */
export class Caller {
  constructor(
    readonly icu: Icu,
    readonly method: string,
  ) {}

  static of(context: Icu | Caller, method: string): Caller {
    return context instanceof Caller ? context : new Caller(context, method);
  }
}

/** The locale V8 answers inside Convex's runtime when none is requested or available. */
export const DEFAULT_LOCALE = "en-US";

/**
 * The locale half of ECMA-402 as V8 computes it (`src/objects/intl-objects.cc`): language tags
 * canonicalized, locale lists, `LookupMatcher` (V8's best fit matcher is off), and the Unicode
 * extension keywords a service keeps. `tag` decodes an `Intl.Locale`, which `Locale` installs.
 */
export class Icu {
  constructor(
    readonly natives: IntlNatives,
    readonly tag: (value: unknown) => string | undefined,
  ) {}

  /** ECMA-402's `CanonicalizeUnicodeLocaleId` of a string, or V8's `RangeError`. */
  canonical(tag: string): string {
    if (!Icu.structural(tag)) throw new RangeError(`Invalid language tag: ${tag}`);
    if ((/^[a-z]{2}$/.test(tag) && !LEGACY.has(tag)) || tag === "fil") return tag;
    const out = this.natives.canonical(tag);
    if (out === "") throw new RangeError(`Invalid language tag: ${tag.toLowerCase()}`);
    return out;
  }

  /** ECMA-402's `CanonicalizeLocaleList`. */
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

  /**
   * ECMA-402's `ResolveLocale` with the lookup matcher: the first requested locale with an
   * available prefix (or the default), and the keywords of its Unicode extension that are
   * `relevant` and valid, as `LookupAndValidateUnicodeExtensions` keeps them.
   */
  resolve(service: Service, requested: string[], relevant: string[]): Resolved {
    for (const locale of requested) {
      const { base, extension } = split(locale);
      const available = this.natives.available(service, base);
      if (available !== "")
        return { base: available, keywords: this.keywords(available, extension, relevant) };
    }
    return { base: DEFAULT_LOCALE, keywords: new Map() };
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

  /** Whether `value` is a valid value of the extension `key` for `base`. */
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

  /** ECMA-402's `SupportedLocales` with the lookup matcher. */
  supported(service: Service, locales: unknown, options: unknown, method: string): string[] {
    const requested = this.locales(locales);
    new Options(Options.coerce(options, method).object, method).string(
      "localeMatcher",
      ["best fit", "lookup"],
      "best fit",
    );
    return requested.filter((locale) => this.natives.available(service, split(locale).base) !== "");
  }

  /** V8's `JSLocale::StartsWithUnicodeLanguageId`. */
  static structural(tag: string): boolean {
    return structural(tag);
  }

  /** A resolved locale as a language tag, its keywords sorted, a `true` value left out. */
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

/** The deprecated and legacy two-letter languages V8 sends through ICU's canonicalization. */
const LEGACY = new Set(["in", "iw", "ji", "jw", "mo", "sh", "tl", "no"]);

/** A tag without its extensions, and its first Unicode extension's subtags. */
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

/** V8's `JSLocale::StartsWithUnicodeLanguageId`. */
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
