import { Options } from "../intl/options";
import { Brand } from "./brand";
import { Core } from "./core";
import { Made } from "./made";
import { Duration } from "./duration";
import type { Laid } from "../../../../../../docs/spec/runtime/shim.yaml";

const NAME = "Temporal.PlainTime";

/** {@link Laid} */
export class PlainTime {
  readonly #made: Made;

  static readonly brand = new Brand<PlainTime>("PlainTime", "PlainTime", (value) =>
    typeof value === "object" && value !== null && #made in value
      ? { self: value, core: value.#made.core, value: value.#made.value }
      : undefined,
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

  static made(core: Core, value: object): PlainTime {
    return new PlainTime(new Made(core, value));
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

  add(duration: unknown): PlainTime {
    const self = PlainTime.brand.receive(this, "add");
    return PlainTime.made(self.#made.core, self.#made.moved("add", duration));
  }

  subtract(duration: unknown): PlainTime {
    const self = PlainTime.brand.receive(this, "subtract");
    return PlainTime.made(self.#made.core, self.#made.moved("subtract", duration));
  }

  with(fields: unknown, options?: unknown): PlainTime {
    const self = PlainTime.brand.receive(this, "with");
    const partial = Core.partial(fields);
    if (partial === undefined)
      throw Core.type("Argument to with() must contain some date/time fields.");
    const record = Core.time(partial, true);
    record.overflow = Core.overflow(options, `${NAME}.prototype.with`);
    return PlainTime.made(self.#made.core, self.#made.call("with", undefined, record));
  }

  until(other: unknown, options?: unknown): Duration {
    return PlainTime.brand.receive(this, "until").#difference("until", other, options);
  }

  since(other: unknown, options?: unknown): Duration {
    return PlainTime.brand.receive(this, "since").#difference("since", other, options);
  }

  #difference(op: string, other: unknown, options: unknown): Duration {
    const method = `${NAME}.prototype.${op}`;
    const target = this.#made.core.time(other, undefined, method);
    return Duration.made(this.#made.core, this.#made.difference(op, target, options, method));
  }

  round(roundTo: unknown): PlainTime {
    const self = PlainTime.brand.receive(this, "round");
    return PlainTime.made(
      self.#made.core,
      self.#made.rounded(roundTo, "Temporal.PlainDateTime.prototype.round"),
    );
  }

  equals(other: unknown): unknown {
    const self = PlainTime.brand.receive(this, "equals");
    const method = `${NAME}.prototype.equals`;
    return self.#made.ask("equals", self.#made.core.time(other, undefined, method));
  }

  toLocaleString(locales?: unknown, options?: unknown): unknown {
    return PlainTime.brand
      .receive(this, "toLocaleString")
      .#made.localized(this, locales, options, NAME);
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

  toJSON(): unknown {
    return PlainTime.brand.receive(this, "toJSON").#made.json();
  }

  valueOf(): never {
    throw Made.unordered(NAME);
  }
}
