import { Builtins } from "./builtins";
import { Caller, Icu, Service } from "./icu";
import { NumberFormat } from "./number";
import { Options } from "./options";

/** A part of a formatted date. */
export interface DatePart {
  type: string;
  value: string;
  source?: string;
}

/** Which fields a formatter must show (V8's `RequiredOption`). */
export type DateRequired = "date" | "time" | "any";

/** Which fields a formatter shows when none is asked for (V8's `DefaultsOption`). */
export type DateDefaults = "date" | "time" | "all";

/**
 * How the language constructs a formatter on an application's behalf (`Date.prototype.toLocale*`
 * and the Temporal `toLocaleString`s): the method its errors name, the fields it requires and
 * defaults to, and a `ZonedDateTime`'s own time zone.
 */
export interface DateRequest {
  icu: Icu;
  method: string;
  required: DateRequired;
  defaults: DateDefaults;
  zone?: string;
}

type Style = "full" | "long" | "medium" | "short";

const STYLES: readonly Style[] = ["full", "long", "medium", "short"];
const TEXTS = ["narrow", "long", "short"] as const;
const NUMERIC = ["2-digit", "numeric"] as const;
const ZONE_NAMES = [
  "long",
  "short",
  "longOffset",
  "shortOffset",
  "longGeneric",
  "shortGeneric",
] as const;

/** A component option: its property, values, and the skeleton each value asks for. */
interface Component {
  name: string;
  values: readonly string[];
  skeleton: Record<string, string>;
}

/** V8's `BuildPatternItems`: the components in the order V8 reads them, the hour left out. */
const COMPONENTS: Component[] = [
  { name: "weekday", values: TEXTS, skeleton: { narrow: "EEEEE", long: "EEEE", short: "EEE" } },
  { name: "era", values: TEXTS, skeleton: { narrow: "GGGGG", long: "GGGG", short: "GGG" } },
  { name: "year", values: NUMERIC, skeleton: { "2-digit": "yy", numeric: "y" } },
  {
    name: "month",
    values: ["narrow", "long", "short", "2-digit", "numeric"],
    skeleton: { narrow: "MMMMM", long: "MMMM", short: "MMM", "2-digit": "MM", numeric: "M" },
  },
  { name: "day", values: NUMERIC, skeleton: { "2-digit": "dd", numeric: "d" } },
  { name: "dayPeriod", values: TEXTS, skeleton: { narrow: "BBBBB", long: "BBBB", short: "B" } },
  { name: "hour", values: NUMERIC, skeleton: {} },
  { name: "minute", values: NUMERIC, skeleton: { "2-digit": "mm", numeric: "m" } },
  { name: "second", values: NUMERIC, skeleton: { "2-digit": "ss", numeric: "s" } },
  {
    name: "timeZoneName",
    values: ZONE_NAMES,
    skeleton: {
      long: "zzzz",
      short: "z",
      longOffset: "OOOO",
      shortOffset: "O",
      longGeneric: "vvvv",
      shortGeneric: "v",
    },
  },
];

/** What `resolvedOptions` reads back from a pattern (V8's `PatternItems`), longest first. */
const PATTERN_ITEMS: Array<[string, Array<[string, string]>]> = [
  [
    "weekday",
    [
      ["EEEEE", "narrow"],
      ["EEEE", "long"],
      ["EEE", "short"],
      ["ccccc", "narrow"],
      ["cccc", "long"],
      ["ccc", "short"],
    ],
  ],
  [
    "era",
    [
      ["GGGGG", "narrow"],
      ["GGGG", "long"],
      ["GGG", "short"],
    ],
  ],
  [
    "year",
    [
      ["yy", "2-digit"],
      ["y", "numeric"],
    ],
  ],
  [
    "month",
    [
      ["MMMMM", "narrow"],
      ["MMMM", "long"],
      ["MMM", "short"],
      ["MM", "2-digit"],
      ["M", "numeric"],
      ["LLLLL", "narrow"],
      ["LLLL", "long"],
      ["LLL", "short"],
      ["LL", "2-digit"],
      ["L", "numeric"],
    ],
  ],
  [
    "day",
    [
      ["dd", "2-digit"],
      ["d", "numeric"],
    ],
  ],
  [
    "dayPeriod",
    [
      ["BBBBB", "narrow"],
      ["bbbbb", "narrow"],
      ["BBBB", "long"],
      ["bbbb", "long"],
      ["B", "short"],
      ["b", "short"],
    ],
  ],
  [
    "hour",
    [
      ["HH", "2-digit"],
      ["H", "numeric"],
      ["hh", "2-digit"],
      ["h", "numeric"],
      ["kk", "2-digit"],
      ["k", "numeric"],
      ["KK", "2-digit"],
      ["K", "numeric"],
    ],
  ],
  [
    "minute",
    [
      ["mm", "2-digit"],
      ["m", "numeric"],
    ],
  ],
  [
    "second",
    [
      ["ss", "2-digit"],
      ["s", "numeric"],
    ],
  ],
  [
    "timeZoneName",
    [
      ["zzzz", "long"],
      ["z", "short"],
      ["OOOO", "longOffset"],
      ["O", "shortOffset"],
      ["vvvv", "longGeneric"],
      ["v", "shortGeneric"],
    ],
  ],
];

/** The hour skeleton of each hour cycle, two digits then numeric (V8's `GetPatternData`). */
const HOURS: Record<string, [string, string]> = {
  h11: ["KK", "K"],
  h12: ["hh", "h"],
  h23: ["HH", "H"],
  h24: ["kk", "k"],
  "": ["jj", "j"],
};

/**
 * `Intl.DateTimeFormat` as V8 builds it (`src/objects/js-date-time-format.cc`
 * `CreateDateTimeFormat`): options read in V8's order with V8's texts, the pattern chosen by
 * `__native.intl.dateFormat` as ICU4C's pattern generator chooses it, and Convex's
 * `patchDateTimeFormat` applied (`format` and `formatToParts` of `undefined` read the run's
 * clock).
 */
export class DateTimeFormat {
  readonly #icu: Icu;
  readonly #index: number;
  readonly #pattern: string;
  readonly #locale: string;
  readonly #calendar: string;
  readonly #numbering: string;
  readonly #timeZone: string;
  readonly #cycle: string;
  readonly #dateStyle: Style | undefined;
  readonly #timeStyle: Style | undefined;
  #bound: ((value?: unknown) => string) | undefined;

  constructor(context: Icu | Caller | DateRequest, locales?: unknown, options?: unknown) {
    const request = DateTimeFormat.request(context);
    const { icu, method } = request;
    this.#icu = icu;
    const requested = icu.locales(locales);
    const read = Options.coerce(options, method);
    read.string("localeMatcher", ["best fit", "lookup"], "best fit");
    const calendar = read.text("calendar");
    if (calendar !== undefined && !Options.alphanumeric(calendar)) {
      throw new RangeError(`Invalid calendar : ${calendar}`);
    }
    const numbering = read.text("numberingSystem");
    if (numbering !== undefined && !Options.alphanumeric(numbering)) {
      throw new RangeError(`Invalid numberingSystem : ${numbering}`);
    }
    const hour12 = read.boolean("hour12");
    let hourCycle: string = read.string("hourCycle", ["h11", "h12", "h23", "h24"]) ?? "";
    const optionCycle = hourCycle;
    if (hour12 !== undefined) hourCycle = "";
    const resolved = icu.resolve(Service.Date, requested, ["nu", "ca", "hc"]);
    const keywords = resolved.keywords;
    const validCalendar =
      calendar !== undefined && icu.natives.valid("ca", calendar, resolved.base);
    const validNumbering =
      numbering !== undefined && icu.natives.valid("nu", numbering, resolved.base);
    const ca = keywords.get("ca");
    if (validCalendar && ca !== undefined && ca !== calendar) keywords.delete("ca");
    const nu = keywords.get("nu");
    if (validNumbering && nu !== undefined && nu !== numbering) keywords.delete("nu");
    const shown = new Map(keywords);
    const data = new Map(keywords);
    if (validCalendar) data.set("ca", calendar);
    if (validNumbering) data.set("nu", numbering);
    const tag = Icu.format({ base: resolved.base, keywords: data });
    const fallback = icu.natives.cycle(tag);
    const extension = keywords.get("hc") ?? "";
    let hc = optionCycle !== "" && hour12 === undefined ? optionCycle : extension;
    if (hour12 === true) {
      hc =
        fallback === "h11" || fallback === "h12"
          ? fallback
          : region(resolved.base) === "JP"
            ? "h11"
            : "h12";
    } else if (hour12 === false) {
      hc = fallback === "h23" || fallback === "h24" ? fallback : "h23";
    } else if (hc === "") {
      hc = fallback;
    }
    const zoneOption = read.get("timeZone");
    let zoneName: string;
    if (zoneOption === undefined) {
      zoneName = request.zone ?? "UTC";
    } else {
      if (request.zone !== undefined)
        throw new TypeError(`Invalid time zone specified: ${request.zone}`);
      zoneName = Options.toText(zoneOption);
    }
    const timeZone = icu.natives.timeZone(zoneName);
    if (timeZone === "") throw new RangeError(`Invalid time zone specified: ${zoneName}`);
    const components = new Set<string>();
    let skeleton = "";
    for (const component of COMPONENTS) {
      if (component.name === "timeZoneName") {
        const digits = read.number("fractionalSecondDigits", 1, 3, 0);
        if (digits > 0) components.add("fractionalSecondDigits");
        skeleton += "S".repeat(digits);
      }
      const value = read.string(component.name, component.values);
      if (value === undefined) continue;
      components.add(component.name);
      const [two, numeric] = HOURS[hc] ?? ["jj", "j"];
      skeleton +=
        component.name === "hour"
          ? value === "2-digit"
            ? two
            : numeric
          : (component.skeleton[value] ?? "");
    }
    read.string("formatMatcher", ["best fit", "basic"], "best fit");
    const dateStyle = read.string("dateStyle", STYLES);
    const timeStyle = read.string("timeStyle", STYLES);
    let cycle = timeStyle === undefined ? "" : hc;
    let spec: string;
    if (dateStyle !== undefined || timeStyle !== undefined) {
      if (components.size > 0) throw new TypeError("Invalid option : option");
      if (request.required === "date" && timeStyle !== undefined)
        throw new TypeError("Invalid option : timeStyle");
      if (request.required === "time" && dateStyle !== undefined)
        throw new TypeError("Invalid option : dateStyle");
      spec = `date=${dateStyle ?? ""};time=${timeStyle ?? ""};cycle=${cycle}`;
    } else {
      let needDefaults = true;
      if (request.required !== "time") {
        for (const name of ["weekday", "year", "month", "day"])
          if (components.has(name)) needDefaults = false;
      }
      if (request.required !== "date") {
        for (const name of ["dayPeriod", "hour", "minute", "second", "fractionalSecondDigits"]) {
          if (components.has(name)) needDefaults = false;
        }
      }
      if (needDefaults && request.defaults !== "time") skeleton += "yMd";
      if (needDefaults && request.defaults !== "date") {
        skeleton += hc === "h12" ? "hms" : hc === "h11" ? "Kms" : hc === "h24" ? "kms" : "Hms";
      }
      cycle = components.has("hour") ? hc : "";
      spec = `skeleton=${skeleton};cycle=${cycle}`;
    }
    if ((hour12 !== undefined || optionCycle !== "") && extension !== "" && cycle !== extension) {
      shown.delete("hc");
    }
    const full = `${spec};zone=${zoneName}`;
    const [index, pattern, resolvedCalendar, resolvedNumbering] = icu.natives.dateFormat(tag, full);
    this.#index = index;
    this.#pattern = pattern;
    this.#locale = Icu.format({ base: resolved.base, keywords: shown });
    this.#calendar = resolvedCalendar;
    this.#numbering = resolvedNumbering;
    this.#timeZone = timeZone;
    this.#cycle = cycle;
    this.#dateStyle = dateStyle;
    this.#timeStyle = timeStyle;
  }

  private static request(context: Icu | Caller | DateRequest): DateRequest {
    if (context instanceof Icu)
      return { icu: context, method: "Intl.DateTimeFormat", required: "any", defaults: "date" };
    if (context instanceof Caller) {
      return { icu: context.icu, method: context.method, required: "any", defaults: "date" };
    }
    return context;
  }

  /** `value` when it is a date format, else V8's `TypeError` for `method`. */
  static receive(value: unknown, method: string): DateTimeFormat {
    if (typeof value === "object" && value !== null && #index in value) return value;
    throw Builtins.incompatible(method, value);
  }

  /** A formatted date. */
  static text(format: DateTimeFormat, value: unknown): string {
    return DateTimeFormat.flat(format, value)
      .filter((_, at) => at % 2 === 1)
      .join("");
  }

  /** The parts of a date, as `formatToParts` answers them. */
  static parts(format: DateTimeFormat, value: unknown): DatePart[] {
    const flat = DateTimeFormat.flat(format, value);
    const out: DatePart[] = [];
    for (let at = 0; at + 1 < flat.length; at += 2)
      out.push({ type: flat[at] ?? "", value: flat[at + 1] ?? "" });
    return out;
  }

  /** V8's `HandleDateTimeValue`, then the formatter writing it. */
  private static flat(format: DateTimeFormat, value: unknown): string[] {
    return format.#icu.natives.formatDate(format.#index, format.#value(value));
  }

  #value(value: unknown): number {
    const ms = clip(NumberFormat.number(value));
    if (Number.isNaN(ms)) throw new RangeError("Invalid time value");
    return ms;
  }

  resolvedOptions(): Record<string, unknown> {
    const self = DateTimeFormat.receive(this, "UnwrapDateTimeFormat");
    const out: Record<string, unknown> = {
      locale: self.#locale,
      calendar: self.#calendar,
      numberingSystem: self.#numbering,
      timeZone: self.#timeZone,
    };
    if (self.#cycle !== "") {
      out.hourCycle = self.#cycle;
      out.hour12 = self.#cycle === "h11" || self.#cycle === "h12";
    }
    if (self.#dateStyle === undefined && self.#timeStyle === undefined) {
      const pattern = self.#pattern;
      for (const [name, pairs] of PATTERN_ITEMS) {
        if (name === "timeZoneName") {
          let digits = 0;
          for (const ch of pattern) if (ch === "S" && digits < 3) digits += 1;
          if (digits > 0) out.fractionalSecondDigits = digits;
        }
        for (const [skeleton, value] of pairs) {
          if (pattern.includes(skeleton)) {
            out[name] = value;
            break;
          }
        }
      }
    }
    if (self.#dateStyle !== undefined) out.dateStyle = self.#dateStyle;
    if (self.#timeStyle !== undefined) out.timeStyle = self.#timeStyle;
    return out;
  }

  formatToParts(value?: unknown): DatePart[] {
    const self = DateTimeFormat.receive(this, "Intl.DateTimeFormat.prototype.formatToParts");
    return DateTimeFormat.parts(self, value === undefined ? now() : value);
  }

  get format(): (value?: unknown) => string {
    if ((typeof this !== "object" || this === null) && typeof this !== "function") {
      throw Builtins.incompatible("get Intl.DateTimeFormat.prototype.format", this);
    }
    const self = DateTimeFormat.receive(this, "UnwrapDateTimeFormat");
    if (self.#bound === undefined) {
      const bound = (value?: unknown): string =>
        DateTimeFormat.text(self, value === undefined ? now() : value);
      self.#bound = Builtins.named(bound, "", 1);
    }
    return self.#bound;
  }

  formatRange(start: unknown, end: unknown): string {
    const self = DateTimeFormat.receive(this, "Intl.DateTimeFormat.prototype.formatRange");
    return DateTimeFormat.range(self, start, end)
      .map((part) => part.value)
      .join("");
  }

  formatRangeToParts(start: unknown, end: unknown): DatePart[] {
    const self = DateTimeFormat.receive(this, "Intl.DateTimeFormat.prototype.formatRangeToParts");
    return DateTimeFormat.range(self, start, end);
  }

  /** V8's `FormatRangeCommon`. */
  private static range(self: DateTimeFormat, start: unknown, end: unknown): DatePart[] {
    if (start === undefined || end === undefined) throw new TypeError("Invalid time value");
    const first = self.#value(NumberFormat.number(start));
    const second = self.#value(NumberFormat.number(end));
    const flat = self.#icu.natives.formatDateRange(self.#index, first, second);
    const out: DatePart[] = [];
    for (let at = 0; at + 2 < flat.length; at += 3) {
      out.push({ type: flat[at] ?? "", value: flat[at + 1] ?? "", source: flat[at + 2] ?? "" });
    }
    return out;
  }
}

/** The run's clock, as Convex's `patchDateTimeFormat` reads it. */
const clock = Date.now;

function now(): number {
  return Reflect.apply(clock, Date, []);
}

/** ECMA-262's `TimeClip`. */
function clip(value: number): number {
  if (!Number.isFinite(value) || Math.abs(value) > 8.64e15) return Number.NaN;
  return Math.trunc(value) + 0;
}

/** The region subtag of a language tag, or `""`. */
function region(tag: string): string {
  for (const subtag of tag.split("-").slice(1)) {
    if (/^(?:[A-Z]{2}|[0-9]{3})$/.test(subtag)) return subtag;
  }
  return "";
}
