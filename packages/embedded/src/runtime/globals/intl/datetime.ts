import { TemporalFields, type TemporalKind, type TemporalSlots } from "../temporal/fields";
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

/** The skeleton characters of the components an application asked for (V8's `ExplicitComponentsSet`). */
const EXPLICIT: Record<string, string> = {
  weekday: "Ec",
  era: "G",
  year: "y",
  month: "ML",
  day: "d",
  dayPeriod: "Bb",
  hour: "HhKk",
  minute: "m",
  second: "s",
  timeZoneName: "zOv",
  fractionalSecondDigits: "S",
};

/** The pattern a formatter writes one Temporal kind with, made when first asked for. */
interface Variant {
  index: number;
}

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
  readonly #tag: string;
  readonly #spec: string;
  readonly #pattern: string;
  readonly #skeleton: string;
  readonly #locale: string;
  readonly #calendar: string;
  readonly #numbering: string;
  readonly #timeZone: string;
  readonly #cycle: string;
  readonly #dateStyle: Style | undefined;
  readonly #timeStyle: Style | undefined;
  readonly #components: Set<string>;
  readonly #zoned: boolean;
  readonly #variants = new Map<TemporalKind, Variant | undefined>();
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
    const full = `${spec};calendar=${data.get("ca") ?? ""};numbering=${data.get("nu") ?? ""};zone=${zoneName}`;
    const [index, pattern, resolvedCalendar, resolvedNumbering, patternSkeleton] =
      icu.natives.dateFormat(tag, full);
    this.#index = index;
    this.#tag = tag;
    this.#spec = `calendar=${data.get("ca") ?? ""};numbering=${data.get("nu") ?? ""};zone=${zoneName}`;
    this.#pattern = pattern;
    this.#skeleton = patternSkeleton;
    this.#locale = Icu.format({ base: resolved.base, keywords: shown });
    this.#calendar = resolvedCalendar;
    this.#numbering = resolvedNumbering;
    this.#timeZone = timeZone;
    this.#cycle = cycle;
    this.#dateStyle = dateStyle;
    this.#timeStyle = timeStyle;
    this.#components = components;
    this.#zoned = request.zone !== undefined;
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

  /**
   * A Temporal value's `toLocaleString` (V8's `TemporalToLocaleString` and
   * `TemporalZonedDateTimeToLocaleString`): a formatter made with the fields its kind requires
   * and defaults to, a zoned value's in its own time zone and formatted as its instant.
   */
  static localized(
    icu: Icu,
    value: object,
    locales: unknown,
    options: unknown,
    method: string,
  ): string {
    const slots = TemporalFields.decode(value);
    if (slots === undefined)
      throw new TypeError(`Invalid argument for Temporal ${Builtins.receiver(value)}`);
    const kind = slots.kind;
    const required: DateRequired =
      kind === "PlainTime"
        ? "time"
        : kind.startsWith("Plain") && kind !== "PlainDateTime"
          ? "date"
          : "any";
    const defaults: DateDefaults =
      required === "time" ? "time" : required === "date" ? "date" : "all";
    const zone = kind === "ZonedDateTime" ? slots.timeZone : undefined;
    const format = new DateTimeFormat({ icu, method, required, defaults, zone }, locales, options);
    if (kind !== "ZonedDateTime") return DateTimeFormat.text(format, value);
    if (slots.calendar !== "iso8601" && !sameCalendar(slots.calendar, format.#calendar)) {
      throw new RangeError("Mismatched calendars.");
    }
    const { index, ms } = format.#temporal({ ...slots, kind: "Instant" }, value);
    return format.#icu.natives
      .formatDate(index, ms)
      .filter((_, at) => at % 2 === 1)
      .join("");
  }

  /** A formatted date or Temporal value. */
  static text(format: DateTimeFormat, value: unknown): string {
    return DateTimeFormat.flat(format, value)
      .filter((_, at) => at % 2 === 1)
      .join("");
  }

  /** The parts of a date or Temporal value, as `formatToParts` answers them. */
  static parts(format: DateTimeFormat, value: unknown): DatePart[] {
    const flat = DateTimeFormat.flat(format, value);
    const out: DatePart[] = [];
    for (let at = 0; at + 1 < flat.length; at += 2)
      out.push({ type: flat[at] ?? "", value: flat[at + 1] ?? "" });
    return out;
  }

  /** V8's `HandleDateTimeValue`, then the formatter of the value's kind writing it. */
  private static flat(format: DateTimeFormat, value: unknown): string[] {
    const { index, ms } = format.#value(value);
    return format.#icu.natives.formatDate(index, ms);
  }

  #value(value: unknown): { index: number; ms: number } {
    const slots = TemporalFields.decode(value);
    if (slots === undefined) {
      const ms = clip(NumberFormat.number(value));
      if (Number.isNaN(ms)) throw new RangeError("Invalid time value");
      return { index: this.#index, ms };
    }
    return this.#temporal(slots, value);
  }

  #temporal(slots: TemporalSlots, value: unknown): { index: number; ms: number } {
    const kind = slots.kind;
    if (kind === "ZonedDateTime")
      throw new TypeError(`Invalid argument for Temporal ${Builtins.receiver(value)}`);
    if (kind !== "Instant" && kind !== "PlainTime") {
      const iso =
        slots.calendar === "iso8601" && (kind === "PlainDate" || kind === "PlainDateTime");
      if (!iso && !sameCalendar(slots.calendar, this.#calendar))
        throw new RangeError("Mismatched calendars.");
    }
    const dateOnly = kind === "PlainDate" || kind === "PlainYearMonth" || kind === "PlainMonthDay";
    if (dateOnly && this.#dateStyle === undefined && this.#timeStyle !== undefined) {
      throw new TypeError(`Invalid argument for Temporal ${Builtins.receiver(value)}`);
    }
    if (kind === "PlainTime" && this.#dateStyle !== undefined && this.#timeStyle === undefined) {
      throw new TypeError(`Invalid argument for Temporal ${Builtins.receiver(value)}`);
    }
    const variant = this.#variant(kind);
    if (variant === undefined)
      throw new TypeError(`Invalid argument for Temporal ${Builtins.receiver(value)}`);
    const ms =
      kind === "Instant"
        ? (slots.epochMilliseconds ?? 0)
        : utc(
            slots.isoYear,
            slots.isoMonth,
            slots.isoDay,
            slots.hour,
            slots.minute,
            slots.second,
            slots.millisecond,
          );
    return { index: variant.index, ms };
  }

  /** V8's `GetSimpleDateTimeForTemporal`: the formatter of a Temporal kind, or none. */
  #variant(kind: TemporalKind): Variant | undefined {
    if (this.#variants.has(kind)) return this.#variants.get(kind);
    const skeleton = this.#temporalSkeleton(kind);
    let variant: Variant | undefined;
    if (skeleton !== "") {
      const zone = kind === "Instant" ? this.#spec : this.#spec.replace(/zone=.*$/, "zone=+00:00");
      const [index] = this.#icu.natives.dateFormat(
        this.#tag,
        `skeleton=${skeleton};plain=1;${zone}`,
      );
      variant = { index };
    }
    this.#variants.set(kind, variant);
    return variant;
  }

  /** V8's `GetSkeletonForPatternKind`. */
  #temporalSkeleton(kind: TemporalKind): string {
    const best = this.#skeleton;
    if (this.#dateStyle !== undefined || this.#timeStyle !== undefined) {
      if (this.#dateStyle !== undefined) {
        if (kind === "PlainDate") return adjust(best, "EcGyMLd");
        if (kind === "PlainYearMonth") return adjust(best, "GyML");
        if (kind === "PlainMonthDay") return adjust(best, "MLd");
      }
      if (this.#timeStyle !== undefined && kind === "PlainTime") return adjust(best, "hHkKjmsBbaS");
      if (kind === "PlainDateTime") return adjust(best, "EcGyMLdhHkKjmsBbaS");
      return best;
    }
    let keep = "";
    for (const name of this.#components) keep += EXPLICIT[name] ?? "";
    const options = Array.from(best)
      .filter((ch) => keep.includes(ch))
      .join("");
    const any = [...this.#components].some((name) => name !== "era" && name !== "timeZoneName");
    const all = "EcGyMLdhHkKjmsBbaS";
    switch (kind) {
      case "PlainDate":
        return formatOptions(options, any, "EcGyMLd", "yMd", false, true, false, false);
      case "PlainYearMonth":
        return formatOptions(options, any, "GyML", "yM", false, true, false, false);
      case "PlainMonthDay":
        return formatOptions(options, any, "MLd", "Md", false, false, false, false);
      case "PlainTime":
        return formatOptions(options, any, "hHkKjmsBbaS", "jms", false, false, true, false);
      case "PlainDateTime":
        return formatOptions(options, any, all, "yMdjms", false, true, true, false);
      default:
        return formatOptions(options, any, all, "yMdjms", true, true, true, this.#zoned);
    }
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

  /** V8's `FormatRangeCommonWithTemporalSupport`. */
  private static range(self: DateTimeFormat, start: unknown, end: unknown): DatePart[] {
    if (start === undefined || end === undefined) throw new TypeError("Invalid time value");
    const x = TemporalFields.decode(start);
    const y = TemporalFields.decode(end);
    const from = x === undefined ? NumberFormat.number(start) : start;
    const to = y === undefined ? NumberFormat.number(end) : end;
    if ((x !== undefined || y !== undefined) && x?.kind !== y?.kind) {
      throw new TypeError(`Invalid argument for Temporal ${Builtins.receiver(to)}`);
    }
    const first = self.#value(from);
    const second = self.#value(to);
    const flat = self.#icu.natives.formatDateRange(first.index, first.ms, second.ms);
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

/** The epoch milliseconds of an ISO date and time read as UTC. */
function utc(
  year: number,
  month: number,
  day: number,
  hour: number,
  minute: number,
  second: number,
  ms: number,
): number {
  const y = month <= 2 ? year - 1 : year;
  const era = Math.floor(y / 400);
  const yoe = y - era * 400;
  const doy = Math.floor((153 * (month + (month > 2 ? -3 : 9)) + 2) / 5) + day - 1;
  const doe = yoe * 365 + Math.floor(yoe / 4) - Math.floor(yoe / 100) + doy;
  const days = era * 146097 + doe - 719468;
  return days * 86400000 + hour * 3600000 + minute * 60000 + second * 1000 + ms;
}

/** V8's `CalendarEquals`: whether a Temporal calendar is the formatter's. */
function sameCalendar(temporal: string, format: string): boolean {
  if (temporal === format) return true;
  if (format === "islamic")
    return (
      temporal === "islamic-civil" || temporal === "islamic-tbla" || temporal === "islamic-umalqura"
    );
  return false;
}

/** V8's `EqualventSkeletonchar`. */
function equivalent(ch: string): string {
  switch (ch) {
    case "L":
      return "M";
    case "h":
    case "H":
    case "k":
    case "K":
      return "j";
    case "O":
    case "v":
      return "z";
    default:
      return "";
  }
}

/** V8's `AdjustDateTimeStyleFormat`: the skeleton's characters of the allowed fields. */
function adjust(skeleton: string, allowed: string): string {
  let all = allowed;
  for (const ch of allowed) all += equivalent(ch);
  return Array.from(skeleton)
    .filter((ch) => all.includes(ch))
    .join("");
}

/** V8's `GetDateTimeFormat`, over skeleton characters; `""` for none. */
function formatOptions(
  options: string,
  any: boolean,
  required: string,
  defaults: string,
  inherit: boolean,
  era: boolean,
  hours: boolean,
  zoned: boolean,
): string {
  let format = "";
  if (inherit) {
    format = options;
  } else {
    if (era) for (const ch of options) if (ch === "G") format += ch;
    if (hours) for (const ch of options) if ("hHkK".includes(ch)) format += ch;
  }
  const added = new Set(defaults);
  let needDefaults = true;
  let last = "";
  for (const ch of options) {
    if (required.includes(ch)) {
      added.delete(ch);
      const also = equivalent(ch);
      if (also !== "") added.delete(also);
      if (last !== ch) format = format.split(ch).join("");
      format += ch;
      needDefaults = false;
    }
    last = ch;
  }
  if (needDefaults) {
    if (any && !inherit) return "";
    format += [...added].sort().join("");
    if (zoned && !/[zOv]/.test(format)) format += "z";
  }
  return format;
}
