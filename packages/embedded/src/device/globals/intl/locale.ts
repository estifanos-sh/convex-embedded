import { Builtins } from "./builtins";
import { Icu } from "./icu";
import { Options } from "./options";
import { Tag } from "./tag";

const BAD = "Incorrect locale information provided";
const EMPTY = "First argument to Intl.Locale constructor can't be empty or missing";

/** The options `Intl.Locale` writes into its tag's Unicode extension, in V8's order. */
const KEYWORDS: Array<[string, string, readonly string[] | undefined]> = [
  ["calendar", "ca", undefined],
  ["collation", "co", undefined],
  ["firstDayOfWeek", "fw", undefined],
  ["hourCycle", "hc", ["h11", "h12", "h23", "h24"]],
  ["caseFirst", "kf", ["upper", "lower", "false"]],
  ["numeric", "kn", undefined],
  ["numberingSystem", "nu", undefined],
];

const DAYS = ["sun", "mon", "tue", "wed", "thu", "fri", "sat", "sun"];

/**
 * `Intl.Locale` as V8 builds it (`src/objects/js-locale.cc`): the tag canonicalized, the
 * options' subtags and keywords applied, and canonicalized again.
 */
export class Locale {
  readonly #icu: Icu;
  readonly #tag: string;
  readonly #parts: Tag;

  constructor(icu: Icu, tag?: unknown, options?: unknown) {
    this.#icu = icu;
    if (typeof tag !== "string" && (typeof tag !== "object" || tag === null))
      throw new TypeError(EMPTY);
    const written = Locale.tag(tag) ?? String(tag);
    const read = Options.coerce(options, "Intl.Locale");
    if (written === "") throw new RangeError(EMPTY);
    const canonical = icu.natives.canonical(written);
    if (!Icu.structural(written) || canonical === "") throw new RangeError(BAD);
    const parts = Tag.parse(canonical);
    const language = read.text("language");
    if (language !== undefined) {
      if (!/^(?:[a-zA-Z]{2,3}|[a-zA-Z]{5,8})$/.test(language)) throw new RangeError(BAD);
      parts.language = language;
    }
    const script = read.text("script");
    if (script !== undefined) {
      if (!/^[a-zA-Z]{4}$/.test(script)) throw new RangeError(BAD);
      parts.script = script;
    }
    const region = read.text("region");
    if (region !== undefined) {
      if (!/^(?:[a-zA-Z]{2}|[0-9]{3})$/.test(region)) throw new RangeError(BAD);
      parts.region = region;
    }
    const variants = read.text("variants");
    if (variants !== undefined) {
      const list = variants.split("-");
      if (!list.every((variant) => /^(?:[0-9a-zA-Z]{5,8}|[0-9][0-9a-zA-Z]{3})$/.test(variant))) {
        throw new RangeError(BAD);
      }
      if (new Set(list.map((variant) => variant.toLowerCase())).size !== list.length)
        throw new RangeError(BAD);
      parts.variants = list;
    }
    const keywords = new Options(read.object, "locale");
    for (const [name, key, values] of KEYWORDS) {
      let value: string | undefined;
      if (key === "kn") {
        const numeric = keywords.boolean(name);
        value = numeric === undefined ? undefined : String(numeric);
      } else if (values !== undefined) {
        value = keywords.string(name, values);
      } else {
        value = keywords.text(name);
      }
      if (value === undefined) continue;
      if (key === "fw") value = DAYS[Number(/^[0-7]$/.test(value) ? value : NaN)] ?? value;
      if (!/^[0-9a-zA-Z]{3,8}(?:-[0-9a-zA-Z]{3,8})*$/.test(value)) throw new RangeError(BAD);
      parts.keywords.set(key, value);
    }
    const final = icu.natives.canonical(parts.toString());
    if (final === "") throw new RangeError(BAD);
    this.#tag = final;
    this.#parts = Tag.parse(final);
  }

  /** The tag of `value` when it is an `Intl.Locale`. */
  static tag(value: unknown): string | undefined {
    return typeof value === "object" && value !== null && #tag in value ? value.#tag : undefined;
  }

  private static receive(value: unknown, method: string): Locale {
    if (typeof value === "object" && value !== null && #tag in value) return value;
    throw Builtins.incompatible(`Intl.Locale.prototype.${method}`, value);
  }

  /** A keyword's value as V8's `UnicodeKeywordValue` answers it. */
  #keyword(method: string, key: string): string | undefined {
    const value = Locale.receive(this, method).#parts.keywords.get(key);
    if (value === undefined) return undefined;
    if (value === "") return key === "kf" ? "" : "true";
    return value;
  }

  toString(): string {
    return Locale.receive(this, "toString").#tag;
  }

  maximize(): Locale {
    const self = Locale.receive(this, "maximize");
    return new Locale(self.#icu, self.#icu.natives.maximize(self.#tag));
  }

  minimize(): Locale {
    const self = Locale.receive(this, "minimize");
    return new Locale(self.#icu, self.#icu.natives.minimize(self.#tag));
  }

  get language(): string {
    return Locale.receive(this, "language").#parts.language;
  }

  get script(): string | undefined {
    return Locale.receive(this, "script").#parts.script || undefined;
  }

  get region(): string | undefined {
    return Locale.receive(this, "region").#parts.region || undefined;
  }

  get baseName(): string {
    return Locale.receive(this, "baseName").#parts.base;
  }

  get calendar(): string | undefined {
    return this.#keyword("calendar", "ca");
  }

  get caseFirst(): string | undefined {
    return this.#keyword("caseFirst", "kf");
  }

  get collation(): string | undefined {
    return this.#keyword("collation", "co");
  }

  get firstDayOfWeek(): string | undefined {
    return this.#keyword("firstDayOfWeek", "fw");
  }

  get hourCycle(): string | undefined {
    return this.#keyword("hourCycle", "hc");
  }

  get numeric(): boolean {
    return this.#keyword("numeric", "kn") === "true";
  }

  get numberingSystem(): string | undefined {
    return this.#keyword("numberingSystem", "nu");
  }

  getCalendars(): string[] {
    const self = Locale.receive(this, "getCalendars");
    const own = self.#parts.keywords.get("ca");
    return own !== undefined && own !== "" ? [own] : self.#icu.natives.calendars(self.#tag);
  }

  getCollations(): string[] {
    const self = Locale.receive(this, "getCollations");
    const own = self.#parts.keywords.get("co");
    if (own !== undefined && own !== "") return [own];
    return self.#icu.natives.collations(self.#tag).sort();
  }

  getHourCycles(): string[] {
    const self = Locale.receive(this, "getHourCycles");
    const own = self.#parts.keywords.get("hc");
    return [own !== undefined && own !== "" ? own : self.#icu.natives.cycle(self.#tag)];
  }

  getNumberingSystems(): string[] {
    const self = Locale.receive(this, "getNumberingSystems");
    const own = self.#parts.keywords.get("nu");
    return [own !== undefined && own !== "" ? own : self.#icu.natives.numbering(self.#tag)];
  }

  getTimeZones(): string[] | undefined {
    const self = Locale.receive(this, "getTimeZones");
    return self.#parts.region === "" ? undefined : self.#icu.natives.zones(self.#parts.region);
  }

  getTextInfo(): { direction: string } {
    const self = Locale.receive(this, "getTextInfo");
    return { direction: self.#icu.natives.direction(self.#tag) };
  }

  getWeekInfo(): { firstDay: number; weekend: number[] } {
    const self = Locale.receive(this, "getWeekInfo");
    const [firstDay = 1, ...weekend] = self.#icu.natives.week(self.#tag);
    return { firstDay, weekend };
  }

  get variants(): string | undefined {
    const parts = Locale.receive(this, "variants").#parts;
    return parts.variants.length === 0 ? undefined : parts.variants.join("-").toLowerCase();
  }
}
