import { Options } from "../intl/options";
import { Brand } from "./brand";
import { Core } from "./core";
import { Made } from "./made";
import type { TemporalRecord } from "./natives";
import { ZonedDateTime } from "./zoned-date-time";
import type { Laid } from "../../../../../../docs/spec/runtime/shim.yaml";

const NAME = "Temporal.Instant";

/** {@link Laid} */
const LIMIT = 8_640_000_000_000_000_000_000n;

/** {@link Laid} */
export class Instant {
  readonly #made: Made;

  static readonly brand = new Brand<Instant>(
    "Instant",
    "Instant",
    (value) =>
      typeof value === "object" && value !== null && #made in value
        ? { self: value, made: value.#made }
        : undefined,
    (core, value) => new Instant(new Made(core, value)),
  );

  constructor(context: Core | Made, epochNanoseconds?: unknown) {
    if (context instanceof Made) {
      this.#made = context;
      return;
    }
    this.#made = new Made(context, Instant.nanoseconds(context, Instant.bigint(epochNanoseconds)));
  }

  /** {@link Laid} */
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

  /** {@link Laid} */
  static checked(ns: bigint): bigint {
    if (ns < -LIMIT || ns > LIMIT) throw Core.range("Nanoseconds out of range.");
    return ns;
  }

  /** {@link Laid} */
  static nanoseconds(core: Core, ns: bigint): object {
    return core.natives.temporalMake("Instant", { ns: Instant.checked(ns).toString() });
  }

  static read(self: unknown, check: string, name: string): unknown {
    const value = Instant.brand.read(self, check, name);
    return name === "epochNanoseconds" ? BigInt(Core.text(value)) : value;
  }

  static fromEpochMilliseconds(core: Core, milliseconds: unknown): Instant {
    const ms = Core.number(milliseconds);
    if (!Number.isFinite(ms) || Math.trunc(ms) !== ms || ms < -(2 ** 63) || ms >= 2 ** 63) {
      throw Core.range("Expected finite integer.");
    }
    return Instant.brand.made(core, core.natives.temporalMake("Milliseconds", { ms }));
  }

  static fromEpochNanoseconds(core: Core, nanoseconds: unknown): Instant {
    return Instant.brand.made(core, Instant.nanoseconds(core, Instant.bigint(nanoseconds)));
  }

  round(roundTo: unknown): Instant {
    const self = Instant.brand.receive(this, "round");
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
    return Instant.brand.made(
      self.#made.core,
      self.#made.call("round", undefined, { roundingIncrement, roundingMode, smallestUnit }),
    );
  }

  toString(options?: unknown): unknown {
    const self = Instant.brand.receive(this, "toString");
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
    if (zone !== undefined) record.timeZone = self.#made.core.timeZone(zone);
    return self.#made.core.natives.temporalCall(
      "toString",
      self.#made.value,
      undefined,
      undefined,
      record,
    );
  }

  toZonedDateTimeISO(timeZone: unknown): ZonedDateTime {
    const self = Instant.brand.receive(this, "toZonedDateTimeISO");
    const zone = self.#made.core.timeZone(timeZone);
    return ZonedDateTime.brand.made(
      self.#made.core,
      self.#made.call("toZonedDateTimeISO", undefined, { timeZone: zone }),
    );
  }
}
