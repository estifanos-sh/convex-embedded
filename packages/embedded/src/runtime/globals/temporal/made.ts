import { Options } from "../intl/options";
import { Core, type Wanted } from "./core";
import type { TemporalRecord } from "./natives";
import type { Laid } from "../../../../../../docs/spec/runtime/shim.yaml";

/** {@link Laid} */
export class Made {
  constructor(
    readonly core: Core,
    readonly value: object,
  ) {}

  /** {@link Laid} */
  static unordered(name: string): TypeError {
    return new TypeError(
      `Do not use ${name}.prototype.valueOf; use ${name}.prototype.compare for comparison.`,
    );
  }

  ask(op: string, other?: object, record: TemporalRecord = {}, relativeTo?: object): unknown {
    return this.core.natives.temporalCall(op, this.value, other, relativeTo, record);
  }

  call(op: string, other?: object, record: TemporalRecord = {}, relativeTo?: object): object {
    return this.core.object(this.ask(op, other, record, relativeTo));
  }

  moved(op: string, duration: unknown): object {
    return this.call(op, this.core.duration(duration));
  }

  added(op: string, duration: unknown, options: unknown, method: string): object {
    const other = this.core.duration(duration);
    const overflow = Core.overflow(options, method);
    return this.call(op, other, { overflow });
  }

  difference(op: string, target: object, options: unknown, method: string): object {
    const settings = Core.difference(options, method);
    return this.call(op, target, settings);
  }

  calendarDifference(op: string, target: object, options: unknown, method: string): object {
    if (this.core.calendarId(this.value) !== this.core.calendarId(target)) {
      throw new RangeError("Mismatched calendars.");
    }
    return this.difference(op, target, options, method);
  }

  partial(fields: unknown, wanted: Wanted): TemporalRecord {
    const partial = Core.partial(fields);
    if (partial === undefined)
      throw Core.type("Argument to with() must contain some date/time fields.");
    return this.core.fields(this.core.calendarId(this.value), partial, wanted, "partial");
  }

  with(fields: unknown, options: unknown, wanted: Wanted, method: string): object {
    const record = this.partial(fields, wanted);
    record.overflow = Core.overflow(options, method);
    return this.call("with", undefined, record);
  }

  plainDate(item: unknown, wanted: Wanted): object {
    const object = Core.receiver(item);
    if (object === undefined) throw Core.type("year argument must be an object.");
    const record = this.core.fields(this.core.calendarId(this.value), object, wanted, "none");
    return this.call("toPlainDate", undefined, record);
  }

  rounded(roundTo: unknown, method: string, extra?: string): object {
    const options = Core.roundTo(
      roundTo,
      method,
      "Must specify a roundTo parameter.",
      "roundTo must be an object.",
    );
    const roundingIncrement = Core.increment(options);
    const roundingMode = Core.mode(options, "halfExpand");
    const smallestUnit = Core.unit(options, "smallestUnit", true) ?? "nanosecond";
    Core.validate(smallestUnit, "time", extra);
    return this.call("round", undefined, { roundingIncrement, roundingMode, smallestUnit });
  }

  localized(self: object, locales: unknown, options: unknown, name: string): unknown {
    return this.core.localized(
      self,
      locales,
      options,
      "DateTimeFormat",
      `${name}.prototype.toLocaleString`,
    );
  }

  named(options: unknown, method: string): unknown {
    const calendarName = Core.calendarName(Options.object(options, method));
    return this.ask("toString", undefined, { calendarName });
  }

  json(): unknown {
    return this.ask("toString");
  }
}
