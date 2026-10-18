import { Builtins } from "../intl/builtins";
import { Options } from "../intl/options";
import { Core, Made } from "./core";
import type { TemporalRecord } from "./natives";

const NAME = "Temporal.Duration";

const FIELDS = [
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

/** `Temporal.Duration` (V8's `JSTemporalDuration`). */
export class Duration {
  readonly #core: Core;
  readonly #value: object;

  constructor(context: Core | Made, ...fields: unknown[]) {
    if (context instanceof Made) {
      this.#core = context.core;
      this.#value = context.value;
      return;
    }
    this.#core = context;
    const record: TemporalRecord = {};
    FIELDS.forEach((name, at) => {
      const value = fields[at];
      if (value === undefined) return;
      const number = Core.integral(value);
      if (at < 8 && (number < -(2 ** 63) || number >= 2 ** 63))
        throw Core.range("Integer out of range.");
      record[name] = number;
    });
    this.#value = context.natives.temporalMake("Duration", record);
  }

  /** The value of a `Temporal.Duration`. */
  static value(value: unknown): object | undefined {
    return typeof value === "object" && value !== null && #value in value
      ? value.#value
      : undefined;
  }

  static made(core: Core, value: object): Duration {
    return new Duration(new Made(core, value));
  }

  static receive(value: unknown, method: string): Duration {
    if (typeof value === "object" && value !== null && #value in value) return value;
    throw Builtins.incompatible(`${NAME}.prototype.${method}`, value);
  }

  static read(self: unknown, check: string, name: string): unknown {
    const duration = Duration.receive(self, check);
    return duration.#core.natives.temporalGet(duration.#value, name);
  }

  static from(core: Core, item: unknown): Duration {
    return Duration.made(core, core.duration(item));
  }

  static compare(core: Core, one: unknown, two: unknown, options: unknown): unknown {
    const left = core.duration(one);
    const right = core.duration(two);
    const relativeTo = Duration.relative(core, options);
    return core.natives.temporalCall("compare", left, right, relativeTo, {});
  }

  /** The `relativeTo` option of `options`, which may be `undefined`. */
  static relative(core: Core, options: unknown): object | undefined {
    if (options === undefined) return undefined;
    const object = Core.receiver(options);
    if (object === undefined)
      throw new TypeError("Temporal error: Option must be object: relativeTo.");
    return core.relativeTo(object);
  }

  #call(op: string, other?: object, record: TemporalRecord = {}, relativeTo?: object): object {
    return this.#core.object(
      this.#core.natives.temporalCall(op, this.#value, other, relativeTo, record),
    );
  }

  with(fields: unknown): Duration {
    const self = Duration.receive(this, "with");
    const record = Core.durationFields(fields);
    for (const name of FIELDS) {
      if (record[name] === undefined)
        record[name] = Number(self.#core.natives.temporalGet(self.#value, name));
    }
    return Duration.made(self.#core, self.#core.natives.temporalMake("PartialDuration", record));
  }

  negated(): Duration {
    const self = Duration.receive(this, "negated");
    return Duration.made(self.#core, self.#call("negated"));
  }

  abs(): Duration {
    const self = Duration.receive(this, "abs");
    return Duration.made(self.#core, self.#call("abs"));
  }

  add(other: unknown): Duration {
    const self = Duration.receive(this, "add");
    return Duration.made(self.#core, self.#call("add", self.#core.duration(other)));
  }

  subtract(other: unknown): Duration {
    const self = Duration.receive(this, "subtract");
    return Duration.made(self.#core, self.#call("subtract", self.#core.duration(other)));
  }

  round(roundTo: unknown): Duration {
    const self = Duration.receive(this, "round");
    const options = Core.roundTo(
      roundTo,
      `${NAME}.prototype.round`,
      "Must specify a roundTo parameter.",
      "roundTo must be an object.",
    );
    const record: TemporalRecord = {};
    const largest = Core.unit(options, "largestUnit", false);
    if (largest !== undefined) record.largestUnit = largest;
    const relativeTo = self.#core.relativeTo(options.object);
    record.roundingIncrement = Core.increment(options);
    record.roundingMode = Core.mode(options, "halfExpand");
    const smallest = Core.unit(options, "smallestUnit", false);
    Core.validate(smallest, "datetime");
    if (smallest !== undefined) record.smallestUnit = smallest;
    return Duration.made(self.#core, self.#call("round", undefined, record, relativeTo));
  }

  total(totalOf: unknown): unknown {
    const self = Duration.receive(this, "total");
    const options = Core.roundTo(
      totalOf,
      `${NAME}.prototype.total`,
      "Must specify a totalOf parameter",
      "totalOf must be an object.",
      "unit",
    );
    const relativeTo = self.#core.relativeTo(options.object);
    const unit = Core.unit(options, "unit", true) ?? "nanosecond";
    Core.validate(unit, "datetime");
    return self.#core.natives.temporalCall("total", self.#value, undefined, relativeTo, { unit });
  }

  toLocaleString(locales?: unknown, options?: unknown): unknown {
    const self = Duration.receive(this, "toLocaleString");
    return self.#core.localized(
      self,
      locales,
      options,
      "DurationFormat",
      "Temporal.Duration.prototype.toLocaleString",
    );
  }

  toString(options?: unknown): unknown {
    const self = Duration.receive(this, "toString");
    const read = Options.object(options, `${NAME}.prototype.toString`);
    return self.#core.natives.temporalCall(
      "toString",
      self.#value,
      undefined,
      undefined,
      Core.rounding(read),
    );
  }

  toJSON(): unknown {
    const self = Duration.receive(this, "toJSON");
    return self.#core.natives.temporalCall("toString", self.#value, undefined, undefined, {});
  }

  valueOf(): never {
    throw new TypeError(
      `Do not use ${NAME}.prototype.valueOf; use ${NAME}.prototype.compare for comparison.`,
    );
  }
}
