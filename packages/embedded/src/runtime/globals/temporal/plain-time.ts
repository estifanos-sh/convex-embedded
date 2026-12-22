import { Options } from "../intl/options";
import { Brand } from "./brand";
import { Core } from "./core";
import { Made } from "./made";
import type { Laid } from "../../../../../../docs/spec/runtime/shim.yaml";

const NAME = "Temporal.PlainTime";

/** {@link Laid} */
export class PlainTime {
  readonly #made: Made;

  static readonly brand = new Brand<PlainTime>(
    "PlainTime",
    "PlainTime",
    (value) =>
      typeof value === "object" && value !== null && #made in value
        ? { self: value, made: value.#made }
        : undefined,
    (core, value) => new PlainTime(new Made(core, value)),
  );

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
      this.#made = context;
      return;
    }
    const fields = [hour, minute, second, millisecond, microsecond, nanosecond].map((value) =>
      Core.truncationOrZero(value),
    );
    if (!PlainTime.valid(fields)) throw Core.range("Invalid time");
    const [h = 0, mi = 0, s = 0, ms = 0, us = 0, ns = 0] = fields;
    this.#made = new Made(
      context,
      context.natives.temporalMake("PlainTime", {
        hour: h,
        minute: mi,
        second: s,
        millisecond: ms,
        microsecond: us,
        nanosecond: ns,
      }),
    );
  }

  /** {@link Laid} */
  static valid(fields: number[]): boolean {
    const maxima = [23, 59, 59, 999, 999, 999];
    return fields.every((field, at) => field >= 0 && field <= (maxima[at] ?? 0));
  }

  with(fields: unknown, options?: unknown): PlainTime {
    const self = PlainTime.brand.receive(this, "with");
    const partial = Core.partial(fields);
    if (partial === undefined)
      throw Core.type("Argument to with() must contain some date/time fields.");
    const record = Core.time(partial, true);
    record.overflow = Core.overflow(options, `${NAME}.prototype.with`);
    return PlainTime.brand.made(self.#made.core, self.#made.call("with", undefined, record));
  }

  round(roundTo: unknown): PlainTime {
    const self = PlainTime.brand.receive(this, "round");
    return PlainTime.brand.made(
      self.#made.core,
      self.#made.rounded(roundTo, "Temporal.PlainDateTime.prototype.round"),
    );
  }

  toString(options?: unknown): unknown {
    const self = PlainTime.brand.receive(this, "toString");
    const read = Options.object(options, `${NAME}.prototype.toString`);
    return self.#made.core.natives.temporalCall(
      "toString",
      self.#made.value,
      undefined,
      undefined,
      Core.rounding(read),
    );
  }
}
