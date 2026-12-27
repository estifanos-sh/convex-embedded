import { DateTimeFormat } from "../intl/datetime";
import { Options } from "../intl/options";
import { Core, type Wanted } from "./core";
import type { Kind, KindName } from "./kind";
import type { Call, TemporalRecord } from "./natives";
import type { Laid } from "../../../../../../docs/spec/runtime/shim.yaml";

/** {@link Laid} */
export class Made {
  constructor(
    readonly kind: Kind,
    readonly value: object,
  ) {}

  get name(): KindName {
    return this.kind.name;
  }

  get core(): Core {
    return this.kind.temporals.core;
  }

  method(op: string): string {
    return `Temporal.${this.name}.prototype.${op}`;
  }

  ask(op: Call, other?: object, record?: TemporalRecord, relativeTo?: object): unknown {
    return this.core.natives.temporalCall(op, this.value, other, relativeTo, record);
  }

  result(
    name: KindName,
    op: Call,
    other?: object,
    record?: TemporalRecord,
    relativeTo?: object,
  ): object {
    const value = this.core.object(this.ask(op, other, record, relativeTo));
    return this.kind.temporals.kinds[name].wrap(value);
  }

  /** {@link Laid} */
  get #calendared(): boolean {
    return this.name !== "Instant" && this.name !== "PlainTime";
  }

  added(op: "add" | "subtract", duration: unknown, options: unknown): object {
    const other = this.core.duration(duration);
    const record = this.#calendared
      ? { overflow: Core.overflow(options, this.method(op)) }
      : undefined;
    return this.result(this.name, op, other, record);
  }

  /** {@link Laid} */
  differ(op: "until" | "since", other: unknown, options: unknown, named: string = op): object {
    const method = this.method(named);
    const target = this.core.held(this.name, other, undefined, method);
    if (this.#calendared && this.core.calendarId(this.value) !== this.core.calendarId(target)) {
      throw new RangeError("Mismatched calendars.");
    }
    return this.result("Duration", op, target, Core.difference(options, method));
  }

  partial(fields: unknown, wanted: Wanted): TemporalRecord {
    const partial = Core.amended(fields);
    return this.core.fields(this.core.calendarId(this.value), partial, wanted, "partial");
  }

  with(fields: unknown, options: unknown, wanted: Wanted, method = this.method("with")): object {
    const record = this.partial(fields, wanted);
    record.overflow = Core.overflow(options, method);
    return this.result(this.name, "with", undefined, record);
  }

  recalendared(calendar: unknown): object {
    const id = this.core.calendar(calendar);
    return this.result(this.name, "withCalendar", undefined, { calendar: id });
  }

  optional(time: unknown, method: string): object | undefined {
    return time === undefined ? undefined : this.core.time(time, undefined, method);
  }

  timed(time: unknown): object {
    const held = this.optional(time, this.method("withPlainTime"));
    return this.result(this.name, "withPlainTime", held);
  }

  equals(other: unknown): unknown {
    const method = this.method("equals");
    return this.ask("equals", this.core.held(this.name, other, undefined, method));
  }

  plainDate(item: unknown, wanted: Wanted): object {
    const object = Core.receiver(item);
    if (object === undefined) throw Core.type("year argument must be an object.");
    const record = this.core.fields(this.core.calendarId(this.value), object, wanted, "none");
    return this.result("PlainDate", "toPlainDate", undefined, record);
  }

  rounded(roundTo: unknown, extra?: string): object {
    const options = Core.roundTo(
      roundTo,
      "Temporal.PlainDateTime.prototype.round",
      "Must specify a roundTo parameter.",
      "roundTo must be an object.",
    );
    return this.roundedBy(options, extra);
  }

  roundedBy(options: Options, extra?: string): object {
    const roundingIncrement = Core.increment(options);
    const roundingMode = Core.mode(options, "halfExpand");
    const smallestUnit = Core.unit(options, "smallestUnit", true) ?? "nanosecond";
    Core.validate(smallestUnit, "time", extra);
    const record = { roundingIncrement, roundingMode, smallestUnit };
    return this.result(this.name, "round", undefined, record);
  }

  named(options: unknown): unknown {
    const calendarName = Core.calendarName(Options.object(options, this.method("toString")));
    return this.ask("toString", undefined, { calendarName });
  }

  precise(options: unknown): unknown {
    const read = Options.object(options, this.method("toString"));
    return this.ask("toString", undefined, Core.rounding(read));
  }

  json(): unknown {
    return this.ask("toString");
  }

  localized(self: unknown, locales: unknown, options: unknown): unknown {
    return DateTimeFormat.localized(
      this.core.icu,
      this.core.object(self),
      locales,
      options,
      this.method("toLocaleString"),
    );
  }
}

/** {@link Laid} */
export class Instance {
  readonly #made: Made;

  constructor(context: Kind | Made, ...args: unknown[]) {
    this.#made = context instanceof Made ? context : new Made(context, context.construct(args));
  }

  static decode(value: unknown): Made | undefined {
    return typeof value === "object" && value !== null && #made in value ? value.#made : undefined;
  }
}
