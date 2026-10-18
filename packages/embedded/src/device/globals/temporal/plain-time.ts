import { Builtins } from "../intl/builtins";
import { Options } from "../intl/options";
import { Core, Made } from "./core";
import type { TemporalSlots } from "./fields";
import { Duration } from "./duration";

const NAME = "Temporal.PlainTime";

/** `Temporal.PlainTime` (V8's `JSTemporalPlainTime`). */
export class PlainTime {
  readonly #core: Core;
  readonly #value: object;

  constructor(
    context: Core | Made,
    hour?: unknown,
    minute?: unknown,
    second?: unknown,
    millisecond?: unknown,
    microsecond?: unknown,
    nanosecond?: unknown,
  ) {
    if (context instanceof Made) {
      this.#core = context.core;
      this.#value = context.value;
      return;
    }
    this.#core = context;
    const fields = [hour, minute, second, millisecond, microsecond, nanosecond].map((value) =>
      Core.truncationOrZero(value),
    );
    if (!PlainTime.valid(fields)) throw Core.range("Invalid time");
    const [h = 0, mi = 0, s = 0, ms = 0, us = 0, ns = 0] = fields;
    this.#value = context.natives.temporalMake("PlainTime", {
      hour: h,
      minute: mi,
      second: s,
      millisecond: ms,
      microsecond: us,
      nanosecond: ns,
    });
  }

  /** V8's `IsValidTime` of `[hour, minute, second, millisecond, microsecond, nanosecond]`. */
  static valid(fields: number[]): boolean {
    const maxima = [23, 59, 59, 999, 999, 999];
    return fields.every((field, at) => field >= 0 && field <= (maxima[at] ?? 0));
  }

  /** The value of a `Temporal.PlainTime`. */
  static value(value: unknown): object | undefined {
    return typeof value === "object" && value !== null && #value in value
      ? value.#value
      : undefined;
  }

  /** The ISO fields of a `Temporal.PlainTime`, for `Intl.DateTimeFormat`. */
  static slots(value: unknown): TemporalSlots | undefined {
    return typeof value === "object" && value !== null && #value in value
      ? value.#core.slots("PlainTime", value.#value)
      : undefined;
  }

  static made(core: Core, value: object): PlainTime {
    return new PlainTime(new Made(core, value));
  }

  static receive(value: unknown, method: string): PlainTime {
    if (typeof value === "object" && value !== null && #value in value) return value;
    throw Builtins.incompatible(`${NAME}.prototype.${method}`, value);
  }

  static read(self: unknown, check: string, name: string): unknown {
    const time = PlainTime.receive(self, check);
    return time.#core.natives.temporalGet(time.#value, name);
  }

  static from(core: Core, item: unknown, options: unknown): PlainTime {
    return PlainTime.made(core, core.time(item, options, `${NAME}.from`));
  }

  static compare(core: Core, one: unknown, two: unknown): unknown {
    const method = `${NAME}.compare`;
    const left = core.time(one, undefined, method);
    const right = core.time(two, undefined, method);
    return core.natives.temporalCall("compare", left, right, undefined, {});
  }

  #call(
    op: string,
    other?: object,
    record: Record<string, string | number | boolean> = {},
  ): object {
    return this.#core.object(
      this.#core.natives.temporalCall(op, this.#value, other, undefined, record),
    );
  }

  add(duration: unknown): PlainTime {
    const self = PlainTime.receive(this, "add");
    return PlainTime.made(self.#core, self.#call("add", self.#core.duration(duration)));
  }

  subtract(duration: unknown): PlainTime {
    const self = PlainTime.receive(this, "subtract");
    return PlainTime.made(self.#core, self.#call("subtract", self.#core.duration(duration)));
  }

  with(fields: unknown, options?: unknown): PlainTime {
    const self = PlainTime.receive(this, "with");
    const partial = Core.partial(fields);
    if (partial === undefined)
      throw Core.type("Argument to with() must contain some date/time fields.");
    const record = Core.time(partial, true);
    record.overflow = Core.overflow(options, `${NAME}.prototype.with`);
    return PlainTime.made(self.#core, self.#call("with", undefined, record));
  }

  until(other: unknown, options?: unknown): Duration {
    return PlainTime.receive(this, "until").#difference("until", other, options);
  }

  since(other: unknown, options?: unknown): Duration {
    return PlainTime.receive(this, "since").#difference("since", other, options);
  }

  #difference(op: string, other: unknown, options: unknown): Duration {
    const method = `${NAME}.prototype.${op}`;
    const target = this.#core.time(other, undefined, method);
    const settings = Core.difference(options, method);
    return Duration.made(this.#core, this.#call(op, target, settings));
  }

  round(roundTo: unknown): PlainTime {
    const self = PlainTime.receive(this, "round");
    const options = Core.roundTo(
      roundTo,
      "Temporal.PlainDateTime.prototype.round",
      "Must specify a roundTo parameter.",
      "roundTo must be an object.",
    );
    const roundingIncrement = Core.increment(options);
    const roundingMode = Core.mode(options, "halfExpand");
    const smallestUnit = Core.unit(options, "smallestUnit", true) ?? "nanosecond";
    Core.validate(smallestUnit, "time");
    return PlainTime.made(
      self.#core,
      self.#call("round", undefined, { roundingIncrement, roundingMode, smallestUnit }),
    );
  }

  equals(other: unknown): unknown {
    const self = PlainTime.receive(this, "equals");
    const target = self.#core.time(other, undefined, `${NAME}.prototype.equals`);
    return self.#core.natives.temporalCall("equals", self.#value, target, undefined, {});
  }

  toLocaleString(locales?: unknown, options?: unknown): unknown {
    const self = PlainTime.receive(this, "toLocaleString");
    return self.#core.localized(
      self,
      locales,
      options,
      "DateTimeFormat",
      "Temporal.PlainTime.prototype.toLocaleString",
    );
  }

  toString(options?: unknown): unknown {
    const self = PlainTime.receive(this, "toString");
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
    const self = PlainTime.receive(this, "toJSON");
    return self.#core.natives.temporalCall("toString", self.#value, undefined, undefined, {});
  }

  valueOf(): never {
    throw new TypeError(
      `Do not use ${NAME}.prototype.valueOf; use ${NAME}.prototype.compare for comparison.`,
    );
  }
}
