import { Builtins } from "./builtins";
import { Caller, Icu, type Resolved, Service } from "./icu";
import { Options } from "./options";
import type { Located } from "../../../../../../docs/spec/runtime/shim.yaml";

/** {@link Located} */
export interface CollatorResolved {
  locale: string;
  usage: string;
  sensitivity: string;
  ignorePunctuation: boolean;
  collation: string;
  numeric: boolean;
  caseFirst: string;
}

/** {@link Located} */
export class Collator {
  readonly #icu: Icu;
  readonly #index: number;
  readonly #resolved: CollatorResolved;
  #bound: ((x: unknown, y: unknown) => number) | undefined;

  constructor(context: Icu | Caller, locales?: unknown, options?: unknown) {
    const { icu, method } = Caller.of(context, "Intl.Collator");
    this.#icu = icu;
    const list = icu.locales(locales);
    const read = Options.coerce(options, method);
    const usage = read.string("usage", ["sort", "search"], "sort");
    read.string("localeMatcher", ["best fit", "lookup"], "best fit");
    const collation = read.text("collation");
    if (collation !== undefined && !Options.alphanumeric(collation)) {
      throw new RangeError(`Invalid collation : ${collation}`);
    }
    const numeric = read.boolean("numeric");
    const caseFirst = read.string("caseFirst", ["upper", "lower", "false"]);
    const resolved = icu.resolve(Service.Collator, list, ["co", "kn", "kf"]);
    const keywords = resolved.keywords;
    const requested = new Map(keywords);
    const data = new Map(keywords);
    const valid = collation !== undefined && icu.valid(resolved.base, "co", collation);
    if (collation !== undefined) {
      const co = keywords.get("co");
      if (co !== undefined && co !== collation && valid) keywords.delete("co");
    }
    if (usage === "search") {
      data.set("co", "search");
    } else if (collation !== undefined && valid) {
      data.set("co", collation);
      if (!requested.has("co")) keywords.set("co", collation);
    }
    if (numeric !== undefined) {
      data.set("kn", numeric ? "true" : "false");
      const kn = keywords.get("kn");
      if (kn !== undefined && (kn === "false") === numeric) keywords.delete("kn");
    }
    if (caseFirst !== undefined) {
      data.set("kf", caseFirst);
      const kf = keywords.get("kf");
      if (kf !== undefined && kf !== caseFirst) keywords.delete("kf");
    }
    let sensitivity = read.string("sensitivity", ["base", "accent", "case", "variant"]);
    if (sensitivity === undefined && usage === "sort") sensitivity = "variant";
    const punctuation = read.boolean("ignorePunctuation");
    const tag = Icu.format({ base: resolved.base, keywords: data });
    const spec = [
      `sensitivity=${sensitivity ?? ""}`,
      `punctuation=${punctuation === undefined ? "" : punctuation ? "1" : "0"}`,
    ].join(";");
    const [index, ignorePunctuation, sorted, first, strength] = icu.natives.collator(tag, spec);
    this.#index = index;
    const co = data.get("co");
    this.#resolved = {
      locale: Icu.format(resolved),
      usage,
      sensitivity: strength,
      ignorePunctuation: ignorePunctuation === "1",
      collation: co === undefined || co === "search" ? Collator.default(icu, resolved) : co,
      numeric: sorted === "1",
      caseFirst: first,
    };
  }

  /** {@link Located} */
  private static default(icu: Icu, resolved: Resolved): string {
    if (resolved.keywords.get("co") !== undefined) return "default";
    const likely = icu.natives.maximize(resolved.base);
    if (!likely.startsWith("zh-")) return "default";
    return likely.startsWith("zh-Hant") ? "stroke" : "pinyin";
  }

  /** {@link Located} */
  static order(collator: Collator, left: string, right: string): number {
    return collator.#icu.natives.compare(collator.#index, left, right);
  }

  /** {@link Located} */
  static receive(value: unknown, method: string): Collator {
    if (typeof value === "object" && value !== null && #index in value) return value;
    throw Builtins.incompatible(method, value);
  }

  resolvedOptions(): CollatorResolved {
    return { ...Collator.receive(this, "Intl.Collator.prototype.resolvedOptions").#resolved };
  }

  get compare(): (x: unknown, y: unknown) => number {
    const self = Collator.receive(this, "get Intl.Collator.prototype.compare");
    if (self.#bound === undefined) {
      const icu = self.#icu;
      const index = self.#index;
      const bound = (x: unknown, y: unknown): number =>
        icu.natives.compare(index, String(x), String(y));
      self.#bound = Builtins.named(bound, "", 2);
    }
    return self.#bound;
  }
}
