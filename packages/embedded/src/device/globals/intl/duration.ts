import { Core } from "../temporal/core";
import { Builtins } from "./builtins";
import { Caller, Icu, Service } from "./icu";
import { ListFormat } from "./list";
import { NumberFormat, type NumberPart } from "./number";
import { Options } from "./options";

/** A part of a formatted duration. */
export interface DurationPart {
  type: string;
  value: string;
  unit?: string;
}

type Style = "long" | "short" | "narrow" | "digital";
type FieldStyle = "long" | "short" | "narrow" | "numeric" | "2-digit" | "fractional";
type Display = "auto" | "always";

/** A unit's resolved style and display. */
interface Field {
  style: FieldStyle;
  display: Display;
}

const UNITS = [
  "years",
  "months",
  "weeks",
  "days",
  "hours",
  "minutes",
  "seconds",
  "milliseconds",
  "microseconds",
  "nanoseconds",
] as const;

const TEXT = ["long", "short", "narrow"] as const;

/** Each unit's values and the style a digital duration gives it (V8's `GetDurationUnitOptions` calls). */
const VALUES: Record<(typeof UNITS)[number], readonly FieldStyle[]> = {
  years: TEXT,
  months: TEXT,
  weeks: TEXT,
  days: TEXT,
  hours: ["long", "short", "narrow", "numeric", "2-digit"],
  minutes: ["long", "short", "narrow", "numeric", "2-digit"],
  seconds: ["long", "short", "narrow", "numeric", "2-digit"],
  milliseconds: ["long", "short", "narrow", "numeric"],
  microseconds: ["long", "short", "narrow", "numeric"],
  nanoseconds: ["long", "short", "narrow", "numeric"],
};

/** A duration's fields, as numbers. */
type Record10 = Record<(typeof UNITS)[number], number>;

/** A formatted unit: its type, its number's parts, and whether it continues the previous one. */
interface Piece {
  type: string;
  parts: NumberPart[];
  join: boolean;
}

/**
 * `Intl.DurationFormat` as V8 builds it (`src/objects/js-duration-format.cc`): its options read
 * in V8's order, each unit written by an `Intl.NumberFormat` (a unit's style, or digits joined
 * by the locale's time separator), the units joined by `Intl.ListFormat`'s unit list.
 */
export class DurationFormat {
  readonly #icu: Icu;
  readonly #locale: string;
  readonly #tag: string;
  readonly #numberingSystem: string;
  readonly #style: Style;
  readonly #fields: Record<(typeof UNITS)[number], Field>;
  readonly #digits: number | undefined;
  readonly #separator: string;

  constructor(context: Icu | Caller, locales?: unknown, options?: unknown) {
    const { icu, method } = Caller.of(context, "Intl.DurationFormat");
    this.#icu = icu;
    const requested = icu.locales(locales);
    const read = Options.object(options, method);
    read.string("localeMatcher", ["best fit", "lookup"], "best fit");
    const numbering = read.text("numberingSystem");
    if (numbering !== undefined && !Options.alphanumeric(numbering)) {
      throw new RangeError(`Invalid numberingSystem : ${numbering}`);
    }
    const resolved = icu.resolve(Service.Number, requested, ["nu"]);
    const valid = numbering !== undefined && icu.natives.valid("nu", numbering, resolved.base);
    const nu = resolved.keywords.get("nu");
    if (valid && nu !== undefined && nu !== numbering) resolved.keywords.delete("nu");
    this.#locale = Icu.format(resolved);
    const data = new Map(resolved.keywords);
    if (valid) data.set("nu", numbering);
    this.#tag = Icu.format({ base: resolved.base, keywords: data });
    const probe = new NumberFormat(icu, this.#tag);
    this.#numberingSystem = String(probe.resolvedOptions().numberingSystem);
    this.#separator = icu.natives.timeSeparator(this.#tag);
    this.#style = read.string("style", ["long", "short", "narrow", "digital"], "short");
    const fields: Partial<Record<(typeof UNITS)[number], Field>> = {};
    let previous: FieldStyle | undefined;
    for (const unit of UNITS) {
      const field = DurationFormat.field(read, unit, this.#style, previous);
      fields[unit] = field;
      previous = field.style;
    }
    this.#fields = {
      years: fields.years ?? { style: "short", display: "auto" },
      months: fields.months ?? { style: "short", display: "auto" },
      weeks: fields.weeks ?? { style: "short", display: "auto" },
      days: fields.days ?? { style: "short", display: "auto" },
      hours: fields.hours ?? { style: "short", display: "auto" },
      minutes: fields.minutes ?? { style: "short", display: "auto" },
      seconds: fields.seconds ?? { style: "short", display: "auto" },
      milliseconds: fields.milliseconds ?? { style: "short", display: "auto" },
      microseconds: fields.microseconds ?? { style: "short", display: "auto" },
      nanoseconds: fields.nanoseconds ?? { style: "short", display: "auto" },
    };
    this.#digits = read.number("fractionalDigits", 0, 9);
  }

  /** V8's `GetDurationUnitOptions`. */
  private static field(
    read: Options,
    unit: (typeof UNITS)[number],
    base: Style,
    previous: FieldStyle | undefined,
  ): Field {
    let style: FieldStyle | undefined = read.string(unit, VALUES[unit]);
    let display: Display = "always";
    const clock = unit === "hours" || unit === "minutes" || unit === "seconds";
    if (style === undefined) {
      if (base === "digital") {
        if (!clock) display = "auto";
        style =
          unit === "years" || unit === "months" || unit === "weeks" || unit === "days"
            ? "short"
            : "numeric";
      } else if (previous === "fractional" || previous === "numeric" || previous === "2-digit") {
        if (unit !== "minutes" && unit !== "seconds") display = "auto";
        style = "numeric";
      } else {
        display = "auto";
        style = base;
      }
    }
    if (
      style === "numeric" &&
      (unit === "milliseconds" || unit === "microseconds" || unit === "nanoseconds")
    ) {
      style = "fractional";
      display = "auto";
    }
    const chosen = read.string(`${unit}Display`, ["auto", "always"], display);
    const invalid = (): RangeError =>
      new RangeError(`Invalid object : ${Builtins.receiver(read.object)}`);
    if (chosen === "always" && style === "fractional") throw invalid();
    if (previous === "fractional" && style !== "fractional") throw invalid();
    if (previous === "numeric" || previous === "2-digit") {
      if (style !== "fractional" && style !== "numeric" && style !== "2-digit") throw invalid();
      if (unit === "minutes" || unit === "seconds") style = "2-digit";
    }
    return { style, display: chosen };
  }

  /** `value` when it is a duration format, else V8's `TypeError` for `method`. */
  static receive(value: unknown, method: string): DurationFormat {
    if (typeof value === "object" && value !== null && #tag in value) return value;
    throw Builtins.incompatible(method, value);
  }

  /** `Temporal.Duration.prototype.toLocaleString` (V8's `JSDurationFormat::TemporalToLocaleString`). */
  static localized(
    icu: Icu,
    value: unknown,
    locales: unknown,
    options: unknown,
    method: string,
  ): string {
    const format = new DurationFormat(new Caller(icu, method), locales, options);
    return DurationFormat.text(format, value);
  }

  /** A duration's text. */
  static text(format: DurationFormat, value: unknown): string {
    return DurationFormat.parts(format, value)
      .map((part) => part.value)
      .join("");
  }

  /** V8's `ToTemporalDurationAsRecord`. */
  #record(value: unknown): Record10 {
    const natives = this.#icu.natives;
    const duration = new Core(natives, this.#icu).duration(value);
    const out: Partial<Record10> = {};
    for (const unit of UNITS) out[unit] = Number(natives.temporalGet(duration, unit));
    return {
      years: out.years ?? 0,
      months: out.months ?? 0,
      weeks: out.weeks ?? 0,
      days: out.days ?? 0,
      hours: out.hours ?? 0,
      minutes: out.minutes ?? 0,
      seconds: out.seconds ?? 0,
      milliseconds: out.milliseconds ?? 0,
      microseconds: out.microseconds ?? 0,
      nanoseconds: out.nanoseconds ?? 0,
    };
  }

  /** V8's `PartitionDurationFormatPattern`, as parts. */
  static parts(self: DurationFormat, value: unknown): DurationPart[] {
    const record = self.#record(value);
    const pieces = self.#pieces(record);
    const width = self.#style === "long" ? "long" : self.#style === "narrow" ? "narrow" : "short";
    const list = new ListFormat(self.#icu, self.#tag, { type: "unit", style: width });
    const groups: Piece[][] = [];
    for (const piece of pieces) {
      const last = groups[groups.length - 1];
      if (piece.join && last !== undefined) last.push(piece);
      else groups.push([piece]);
    }
    const texts = groups.map((group) =>
      group
        .map(
          (piece, at) =>
            (at === 0 ? "" : self.#separator) + piece.parts.map((part) => part.value).join(""),
        )
        .join(""),
    );
    const out: DurationPart[] = [];
    let element = 0;
    for (const part of ListFormat.parts(list, texts)) {
      if (part.type !== "element") {
        out.push({ type: "literal", value: part.value });
        continue;
      }
      const group = groups[element] ?? [];
      element += 1;
      group.forEach((piece, at) => {
        if (at > 0) out.push({ type: "literal", value: self.#separator });
        for (const number of piece.parts)
          out.push({ type: number.type, value: number.value, unit: piece.type });
      });
    }
    return out;
  }

  /** V8's `DurationRecordToListOfFormattedNumber`. */
  #pieces(record: Record10): Piece[] {
    const out: Piece[] = [];
    const negative = UNITS.some((unit) => record[unit] < 0);
    let sign = true;
    const number = (
      options: Record<string, unknown>,
      value: number | string,
      type: string,
      join: boolean,
    ): void => {
      const signed = sign;
      sign = false;
      let shown = value;
      if (signed && shown === 0 && negative) shown = -0;
      const format = new NumberFormat(this.#icu, this.#tag, {
        roundingMode: "halfExpand",
        ...options,
        ...(signed ? {} : { signDisplay: "never" }),
      });
      const parts = NumberFormat.parts(
        format,
        typeof shown === "number" ? shown : NumberFormat.value(shown),
      );
      out.push({ type, parts, join: join && out.length > 0 });
    };
    const unitOptions = (unit: string, style: FieldStyle): Record<string, unknown> => ({
      style: "unit",
      unit,
      unitDisplay: style,
    });
    const text = (unit: (typeof UNITS)[number], name: string): void => {
      const field = this.#fields[unit];
      const value = record[unit];
      if (value === 0 && field.display === "auto") return;
      number(unitOptions(name, field.style), value, name, false);
    };
    text("years", "year");
    text("months", "month");
    text("weeks", "week");
    text("days", "day");
    const clock = (
      unit: "hours" | "minutes" | "seconds",
      name: string,
      join: boolean,
      required: boolean,
    ): void => {
      const field = this.#fields[unit];
      const value = record[unit];
      if (value === 0 && field.display === "auto" && !required) return;
      if (field.style === "2-digit") {
        number({ minimumIntegerDigits: 2, useGrouping: false }, value, name, join);
      } else if (field.style === "numeric") {
        if (value === 0 && field.display === "auto") return;
        number({ useGrouping: false }, value, name, join);
      } else {
        if (value === 0 && field.display === "auto") return;
        number(unitOptions(name, field.style), value, name, false);
      }
    };
    clock("hours", "hour", false, false);
    const hourDigits =
      this.#fields.hours.style === "numeric" || this.#fields.hours.style === "2-digit";
    const required =
      hourDigits &&
      (this.#fields.hours.display === "always" || record.hours !== 0) &&
      (this.#fields.seconds.display === "always" ||
        record.seconds !== 0 ||
        record.milliseconds !== 0 ||
        record.microseconds !== 0 ||
        record.nanoseconds !== 0);
    clock("minutes", "minute", hourDigits, required);
    const fraction =
      this.#digits === undefined
        ? { minimumFractionDigits: 0, maximumFractionDigits: 9 }
        : { minimumFractionDigits: this.#digits, maximumFractionDigits: this.#digits };
    const fractional = (
      unit: "seconds" | "milliseconds" | "microseconds",
      name: string,
      power: number,
      nanoseconds: bigint,
      whole: bigint,
    ): void => {
      const field = this.#fields[unit];
      if (whole === 0n && nanoseconds === 0n && field.display === "auto") return;
      const digits = (nanoseconds < 0n ? -nanoseconds : nanoseconds)
        .toString()
        .padStart(power, "0");
      const negativeValue = whole < 0n || nanoseconds < 0n;
      const integer = (whole < 0n ? -whole : whole).toString();
      const decimal = `${negativeValue ? "-" : ""}${integer}.${digits}`;
      const options = { ...fraction, roundingMode: "trunc" };
      if (field.style === "2-digit")
        number({ ...options, minimumIntegerDigits: 2, useGrouping: false }, decimal, name, true);
      else if (field.style === "numeric")
        number({ ...options, useGrouping: false }, decimal, name, true);
      else number({ ...options, ...unitOptions(name, field.style) }, decimal, name, false);
    };
    const big = (value: number): bigint => BigInt(value);
    if (this.#fields.milliseconds.style === "fractional") {
      const total =
        big(record.nanoseconds) +
        big(record.microseconds) * 1000n +
        big(record.milliseconds) * 1000000n;
      fractional(
        "seconds",
        "second",
        9,
        total % 1000000000n,
        big(record.seconds) + total / 1000000000n,
      );
      return out;
    }
    clock("seconds", "second", true, false);
    if (this.#fields.microseconds.style === "fractional") {
      const total = big(record.nanoseconds) + big(record.microseconds) * 1000n;
      fractional(
        "milliseconds",
        "millisecond",
        6,
        total % 1000000n,
        big(record.milliseconds) + total / 1000000n,
      );
      return out;
    }
    const small = (unit: "milliseconds" | "microseconds" | "nanoseconds", name: string): void => {
      const field = this.#fields[unit];
      const value = record[unit];
      if (value === 0 && field.display === "auto") return;
      if (field.style === "numeric") number({ useGrouping: false }, value, name, false);
      else number(unitOptions(name, field.style), value, name, false);
    };
    small("milliseconds", "millisecond");
    if (this.#fields.nanoseconds.style === "fractional") {
      const total = big(record.nanoseconds);
      fractional(
        "microseconds",
        "microsecond",
        3,
        total % 1000n,
        big(record.microseconds) + total / 1000n,
      );
      return out;
    }
    small("microseconds", "microsecond");
    small("nanoseconds", "nanosecond");
    return out;
  }

  resolvedOptions(): Record<string, unknown> {
    const self = DurationFormat.receive(this, "Intl.DurationFormat.prototype.resolvedOptions");
    const out: Record<string, unknown> = {
      locale: self.#locale,
      numberingSystem: self.#numberingSystem,
      style: self.#style,
    };
    for (const unit of UNITS) {
      const field = self.#fields[unit];
      out[unit] = field.style === "fractional" ? "numeric" : field.style;
      out[`${unit}Display`] = field.display;
    }
    if (self.#digits !== undefined) out.fractionalDigits = self.#digits;
    return out;
  }

  format(duration: unknown): string {
    const self = DurationFormat.receive(this, "Intl.DurationFormat.prototype.format");
    return DurationFormat.text(self, duration);
  }

  formatToParts(duration: unknown): DurationPart[] {
    const self = DurationFormat.receive(this, "Intl.DurationFormat.prototype.formatToParts");
    return DurationFormat.parts(self, duration);
  }
}
