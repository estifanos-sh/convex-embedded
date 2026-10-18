import { Builtins } from "../intl/builtins";
import { Options } from "../intl/options";
import { Core, Made } from "./core";
import type { TemporalSlots } from "./fields";
import { Duration } from "./duration";
import type { TemporalRecord } from "./natives";
import { ZonedDateTime } from "./zoned-date-time";

const NAME = "Temporal.Instant";

/** The epoch nanoseconds a Temporal instant may be (ECMA-262's time value range). */
const LIMIT = 8_640_000_000_000_000_000_000n;

/** `Temporal.Instant` (V8's `JSTemporalInstant`). */
export class Instant {
  readonly #core: Core;
  readonly #value: object;

  constructor(context: Core | Made, epochNanoseconds?: unknown) {
    if (context instanceof Made) {
      this.#core = context.core;
      this.#value = context.value;
      return;
    }
    this.#core = context;
    this.#value = Instant.nanoseconds(context, Instant.bigint(epochNanoseconds));
  }

  /** V8's `BigInt::FromObject`. */
  static bigint(value: unknown): bigint {
    const primitive = Core.receiver(value) === undefined ? value : Core.primitive(value);
    switch (typeof primitive) {
      case "bigint":
        return primitive;
      case "boolean":
        return primitive ? 1n : 0n;
      case "string":
        try {
          return BigInt(primitive);
        } catch {
          throw new SyntaxError(`Cannot convert ${primitive} to a BigInt`);
        }
      case "symbol":
        throw new TypeError("Cannot convert a Symbol value to a BigInt");
      default:
        throw new TypeError(`Cannot convert ${Core.string(primitive)} to a BigInt`);
    }
  }

  /** V8's `GetI128FromBigInt`: epoch nanoseconds within an instant's range. */
  static checked(ns: bigint): bigint {
    if (ns < -LIMIT || ns > LIMIT) throw Core.range("Nanoseconds out of range.");
    return ns;
  }

  /** V8's `CreateTemporalInstantWithValidityCheck`. */
  static nanoseconds(core: Core, ns: bigint): object {
    return core.natives.temporalMake("Instant", { ns: Instant.checked(ns).toString() });
  }

  /** The value of a `Temporal.Instant`. */
  static value(value: unknown): object | undefined {
    return typeof value === "object" && value !== null && #value in value
      ? value.#value
      : undefined;
  }

  /** The ISO fields of a `Temporal.Instant`, for `Intl.DateTimeFormat`. */
  static slots(value: unknown): TemporalSlots | undefined {
    return typeof value === "object" && value !== null && #value in value
      ? value.#core.slots("Instant", value.#value)
      : undefined;
  }

  static made(core: Core, value: object): Instant {
    return new Instant(new Made(core, value));
  }

  static receive(value: unknown, method: string): Instant {
    if (typeof value === "object" && value !== null && #value in value) return value;
    throw Builtins.incompatible(`${NAME}.prototype.${method}`, value);
  }

  static read(self: unknown, check: string, name: string): unknown {
    const instant = Instant.receive(self, check);
    const value = instant.#core.natives.temporalGet(instant.#value, name);
    return name === "epochNanoseconds" ? BigInt(Core.text(value)) : value;
  }

  static from(core: Core, item: unknown): Instant {
    return Instant.made(core, core.instant(item));
  }

  static fromEpochMilliseconds(core: Core, milliseconds: unknown): Instant {
    const ms = Core.number(milliseconds);
    if (!Number.isFinite(ms) || Math.trunc(ms) !== ms || ms < -(2 ** 63) || ms >= 2 ** 63) {
      throw Core.range("Expected finite integer.");
    }
    return Instant.made(core, core.natives.temporalMake("Milliseconds", { ms }));
  }

  static fromEpochNanoseconds(core: Core, nanoseconds: unknown): Instant {
    return Instant.made(core, Instant.nanoseconds(core, Instant.bigint(nanoseconds)));
  }

  static compare(core: Core, one: unknown, two: unknown): unknown {
    const left = core.instant(one);
    const right = core.instant(two);
    return core.natives.temporalCall("compare", left, right, undefined, {});
  }

  #call(op: string, other?: object, record: TemporalRecord = {}): object {
    return this.#core.object(
      this.#core.natives.temporalCall(op, this.#value, other, undefined, record),
    );
  }

  add(duration: unknown): Instant {
    const self = Instant.receive(this, "add");
    return Instant.made(self.#core, self.#call("add", self.#core.duration(duration)));
  }

  subtract(duration: unknown): Instant {
    const self = Instant.receive(this, "subtract");
    return Instant.made(self.#core, self.#call("subtract", self.#core.duration(duration)));
  }

  until(other: unknown, options?: unknown): Duration {
    return Instant.receive(this, "until").#difference("until", other, options);
  }

  since(other: unknown, options?: unknown): Duration {
    return Instant.receive(this, "since").#difference("since", other, options);
  }

  #difference(op: string, other: unknown, options: unknown): Duration {
    const target = this.#core.instant(other);
    const settings = Core.difference(options, `${NAME}.prototype.${op}`);
    return Duration.made(this.#core, this.#call(op, target, settings));
  }

  round(roundTo: unknown): Instant {
    const self = Instant.receive(this, "round");
    const method = `${NAME}.prototype.round`;
    if (roundTo === undefined) throw Core.type("Must specify a roundTo parameter.");
    const options =
      typeof roundTo === "string"
        ? new Options({ smallestUnit: roundTo }, method)
        : Options.object(roundTo, method);
    const roundingIncrement = Core.increment(options);
    const roundingMode = Core.mode(options, "halfExpand");
    const smallestUnit = Core.unit(options, "smallestUnit", true) ?? "nanosecond";
    Core.validate(smallestUnit, "time");
    return Instant.made(
      self.#core,
      self.#call("round", undefined, { roundingIncrement, roundingMode, smallestUnit }),
    );
  }

  equals(other: unknown): unknown {
    const self = Instant.receive(this, "equals");
    const target = self.#core.instant(other);
    return self.#core.natives.temporalCall("equals", self.#value, target, undefined, {});
  }

  toLocaleString(locales?: unknown, options?: unknown): unknown {
    const self = Instant.receive(this, "toLocaleString");
    return self.#core.localized(
      self,
      locales,
      options,
      "DateTimeFormat",
      "Temporal.Instant.prototype.toLocaleString",
    );
  }

  toString(options?: unknown): unknown {
    const self = Instant.receive(this, "toString");
    const read = Options.object(options, `${NAME}.prototype.toString`);
    const record: TemporalRecord = {};
    const digits = Core.digits(read);
    if (digits !== undefined) record.fractionalSecondDigits = digits;
    record.roundingMode = Core.mode(read, "trunc");
    const smallest = Core.unit(read, "smallestUnit", false);
    const zone = read.get("timeZone");
    Core.validate(smallest, "time");
    if (smallest === "hour") throw new RangeError("smallestUnit value is out of range.");
    if (smallest !== undefined) record.smallestUnit = smallest;
    if (zone !== undefined) record.timeZone = self.#core.timeZone(zone);
    return self.#core.natives.temporalCall("toString", self.#value, undefined, undefined, record);
  }

  toJSON(): unknown {
    const self = Instant.receive(this, "toJSON");
    return self.#core.natives.temporalCall("toString", self.#value, undefined, undefined, {});
  }

  valueOf(): never {
    throw new TypeError(
      `Do not use ${NAME}.prototype.valueOf; use ${NAME}.prototype.compare for comparison.`,
    );
  }

  toZonedDateTimeISO(timeZone: unknown): ZonedDateTime {
    const self = Instant.receive(this, "toZonedDateTimeISO");
    const zone = self.#core.timeZone(timeZone);
    return ZonedDateTime.made(
      self.#core,
      self.#call("toZonedDateTimeISO", undefined, { timeZone: zone }),
    );
  }
}
