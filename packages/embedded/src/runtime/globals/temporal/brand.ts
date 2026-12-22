import { Builtins } from "../intl/builtins";
import type { Core, Wanted } from "./core";
import type { Duration } from "./duration";
import type { TemporalKind, TemporalSlots } from "./fields";
import type { Made } from "./made";
import type { Laid } from "../../../../../../docs/spec/runtime/shim.yaml";

/** {@link Laid} */
export interface Slot<T> {
  readonly self: T;
  readonly made: Made;
}

/** {@link Laid} */
export class Brand<T extends object> {
  constructor(
    readonly name: string,
    readonly kind: TemporalKind | undefined,
    readonly probe: (value: unknown) => Slot<T> | undefined,
    readonly made: (core: Core, value: object) => T,
  ) {}

  /** {@link Laid} */
  get calendared(): boolean {
    return this.kind !== "Instant" && this.kind !== "PlainTime";
  }

  value(value: unknown): object | undefined {
    return this.probe(value)?.made.value;
  }

  /** {@link Laid} */
  slots(value: unknown): TemporalSlots | undefined {
    const slot = this.probe(value);
    return slot === undefined || this.kind === undefined
      ? undefined
      : slot.made.core.slots(this.kind, slot.made.value);
  }

  receive(value: unknown, method: string): T {
    return this.#slot(value, method).self;
  }

  read(self: unknown, check: string, name: string): unknown {
    const { made } = this.#slot(self, check);
    return made.core.natives.temporalGet(made.value, name);
  }

  /** {@link Laid} */
  from(core: Core, item: unknown, options: unknown): T {
    return this.made(core, core.held(this.kind, item, options, `Temporal.${this.name}.from`));
  }

  /** {@link Laid} */
  compare(core: Core, one: unknown, two: unknown): unknown {
    const method = `Temporal.${this.name}.compare`;
    const left = core.held(this.kind, one, undefined, method);
    const right = core.held(this.kind, two, undefined, method);
    return core.natives.temporalCall("compare", left, right, undefined, {});
  }

  /** {@link Laid} */
  added(self: unknown, op: string, duration: unknown, options: unknown): T {
    const { made } = this.#slot(self, op);
    const value = this.calendared
      ? made.added(op, duration, options, this.#method(op))
      : made.moved(op, duration);
    return this.made(made.core, value);
  }

  /** {@link Laid} */
  differ(self: unknown, op: string, other: unknown, options: unknown, named = op): Duration {
    const { made } = this.#slot(self, op);
    const method = this.#method(named);
    const target = made.core.held(this.kind, other, undefined, method);
    return made.core.elapsed(
      this.calendared
        ? made.calendarDifference(op, target, options, method)
        : made.difference(op, target, options, method),
    );
  }

  /** {@link Laid} */
  with(self: unknown, fields: unknown, options: unknown, wanted: Wanted): T {
    const { made } = this.#slot(self, "with");
    return this.made(made.core, made.with(fields, options, wanted, this.#method("with")));
  }

  /** {@link Laid} */
  recalendared(self: unknown, calendar: unknown): T {
    const { made } = this.#slot(self, "withCalendar");
    const id = made.core.calendar(calendar);
    return this.made(made.core, made.call("withCalendar", undefined, { calendar: id }));
  }

  /** {@link Laid} */
  timed(self: unknown, time: unknown): T {
    const { made } = this.#slot(self, "withPlainTime");
    const held =
      time === undefined
        ? undefined
        : made.core.time(time, undefined, this.#method("withPlainTime"));
    return this.made(made.core, made.call("withPlainTime", held));
  }

  /** {@link Laid} */
  equals(self: unknown, other: unknown): unknown {
    const { made } = this.#slot(self, "equals");
    return made.ask("equals", made.core.held(this.kind, other, undefined, this.#method("equals")));
  }

  /** {@link Laid} */
  named(self: unknown, options: unknown): unknown {
    return this.#slot(self, "toString").made.named(options, this.#method("toString"));
  }

  /** {@link Laid} */
  localized(self: unknown, locales: unknown, options: unknown): unknown {
    const slot = this.#slot(self, "toLocaleString");
    return slot.made.localized(slot.self, locales, options, `Temporal.${this.name}`);
  }

  /** {@link Laid} */
  json(self: unknown): unknown {
    return this.#slot(self, "toJSON").made.json();
  }

  /** {@link Laid} */
  unordered(): never {
    const name = `Temporal.${this.name}`;
    throw new TypeError(
      `Do not use ${name}.prototype.valueOf; use ${name}.prototype.compare for comparison.`,
    );
  }

  #method(op: string): string {
    return `Temporal.${this.name}.prototype.${op}`;
  }

  #slot(value: unknown, method: string): Slot<T> {
    const slot = this.probe(value);
    if (slot === undefined)
      throw Builtins.incompatible(`Temporal.${this.name}.prototype.${method}`, value);
    return slot;
  }
}
