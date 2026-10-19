import { Builtins } from "./builtins";
import { Icu, Service } from "./icu";
import { Options } from "./options";

const TYPES = ["language", "region", "script", "currency", "calendar", "dateTimeField"] as const;
const STYLES = ["long", "short", "narrow"] as const;
const FIELDS = [
  "era",
  "year",
  "quarter",
  "month",
  "weekOfYear",
  "weekday",
  "day",
  "dayPeriod",
  "hour",
  "minute",
  "second",
  "timeZoneName",
];

/** V8's `MessageTemplate::kInvalidArgument`, which `of` throws for a malformed code. */
const INVALID = "invalid_argument";

const KINDS = ["language", "region", "script", "currency", "calendar", "dateTimeField"] as const;

/**
 * `Intl.DisplayNames` as V8 builds it (`src/objects/js-display-names.cc`): its options read in
 * V8's order, and names written by ICU4C's `LocaleDisplayNames`, `ucurr_getName` and the date
 * time pattern generator.
 */
export class DisplayNames {
  readonly #icu: Icu;
  readonly #index: number;
  readonly #locale: string;
  readonly #style: (typeof STYLES)[number];
  readonly #type: (typeof TYPES)[number];
  readonly #fallback: "code" | "none";
  readonly #languageDisplay: "dialect" | "standard";

  constructor(icu: Icu, locales?: unknown, options?: unknown) {
    this.#icu = icu;
    const method = "Intl.DisplayNames";
    const requested = icu.locales(locales);
    const read = Options.object(options, method);
    read.string("localeMatcher", ["best fit", "lookup"], "best fit");
    this.#locale = icu.resolve(Service.Date, requested, []).base;
    this.#style = read.string("style", STYLES, "long");
    const type = read.string("type", TYPES);
    if (type === undefined) throw new TypeError(INVALID);
    this.#type = type;
    this.#fallback = read.string("fallback", ["code", "none"], "code");
    const languageDisplay = read.string("languageDisplay", ["dialect", "standard"], "dialect");
    this.#languageDisplay = type === "language" ? languageDisplay : "dialect";
    this.#index = icu.natives.names(
      this.#locale,
      `style=${STYLES.indexOf(this.#style)};dialect=${this.#languageDisplay === "dialect" ? 1 : 0};substitute=${this.#fallback === "code" ? 1 : 0}`,
    );
  }

  /** `value` when it is a display names, else V8's `TypeError` for `method`. */
  static receive(value: unknown, method: string): DisplayNames {
    if (typeof value === "object" && value !== null && #type in value) return value;
    throw Builtins.incompatible(method, value);
  }

  #name(code: string): string | undefined {
    return (
      this.#icu.natives.nameOf(
        this.#index,
        KINDS.indexOf(this.#type),
        code,
        STYLES.indexOf(this.#style),
        this.#fallback === "code",
      ) ?? undefined
    );
  }

  resolvedOptions(): Record<string, unknown> {
    const self = DisplayNames.receive(this, "Intl.DisplayNames.prototype.resolvedOptions");
    const out: Record<string, unknown> = {
      locale: self.#locale,
      style: self.#style,
      type: self.#type,
      fallback: self.#fallback,
    };
    if (self.#type === "language") out.languageDisplay = self.#languageDisplay;
    return out;
  }
  /** `Intl.DisplayNames.prototype.of`. */
  of(code: unknown): string | undefined {
    const self = DisplayNames.receive(this, "Intl.DisplayNames.prototype.of");
    const text = Options.toText(code);
    switch (self.#type) {
      case "language": {
        if (!Icu.structural(text) || /-[0-9a-zA-Z]-/.test(`${text}-`))
          throw new RangeError(INVALID);
        const canonical = self.#icu.natives.canonical(text);
        if (canonical === "") throw new RangeError(INVALID);
        return self.#name(canonical);
      }
      case "region":
        if (!/^(?:[a-zA-Z]{2}|[0-9]{3})$/.test(text)) throw new RangeError(INVALID);
        return self.#name(text);
      case "script":
        if (!/^[a-zA-Z]{4}$/.test(text)) throw new RangeError(INVALID);
        return self.#name(text);
      case "currency":
        if (!/^[a-zA-Z]{3}$/.test(text)) throw new RangeError(INVALID);
        return self.#name(text);
      case "calendar":
        if (!/^[0-9a-zA-Z]{3,8}(?:-[0-9a-zA-Z]{3,8})*$/.test(text)) throw new RangeError(INVALID);
        return self.#name(text);
      default:
        if (!FIELDS.includes(text)) throw new RangeError(INVALID);
        return self.#name(text);
    }
  }
}
