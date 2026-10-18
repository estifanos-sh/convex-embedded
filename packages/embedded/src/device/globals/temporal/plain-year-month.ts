import { Builtins } from "../intl/builtins";
import { Options } from "../intl/options";
import { Core, Made } from "./core";
import type { TemporalSlots } from "./fields";
import { Duration } from "./duration";
import type { TemporalRecord } from "./natives";
import { PlainDate } from "./plain-date";

const NAME = "Temporal.PlainYearMonth";

/** `Temporal.PlainYearMonth` (V8's `JSTemporalPlainYearMonth`). */
export class PlainYearMonth {
  readonly #core: Core;
  readonly #value: object;

  constructor(
    context: Core | Made,
    isoYear?: unknown,
    isoMonth?: unknown,
    calendar?: unknown,
    referenceIsoDay?: unknown,
  ) {
    if (context instanceof Made) {
      this.#core = context.core;
      this.#value = context.value;
      return;
    }
    this.#core = context;
    const year = Core.truncation(isoYear);
    const month = Core.truncation(isoMonth);
    const id = context.canonical(calendar);
    const day = referenceIsoDay === undefined ? 1 : Core.truncation(referenceIsoDay);
    if (!PlainDate.iso(year, month, day)) throw Core.range("Invalid ISO date.");
    this.#value = context.natives.temporalMake("PlainYearMonth", {
      year,
      month,
      day,
      calendar: id,
    });
  }

  /** The value of a `Temporal.PlainYearMonth`. */
  static value(value: unknown): object | undefined {
    return typeof value === "object" && value !== null && #value in value
      ? value.#value
      : undefined;
  }

  /** The ISO fields of a `Temporal.PlainYearMonth`, for `Intl.DateTimeFormat`. */
  static slots(value: unknown): TemporalSlots | undefined {
    return typeof value === "object" && value !== null && #value in value
      ? value.#core.slots("PlainYearMonth", value.#value)
      : undefined;
  }

  static made(core: Core, value: object): PlainYearMonth {
    return new PlainYearMonth(new Made(core, value));
  }

  static receive(value: unknown, method: string): PlainYearMonth {
    if (typeof value === "object" && value !== null && #value in value) return value;
    throw Builtins.incompatible(`${NAME}.prototype.${method}`, value);
  }

  static read(self: unknown, check: string, name: string): unknown {
    const month = PlainYearMonth.receive(self, check);
    return month.#core.natives.temporalGet(month.#value, name);
  }

  static from(core: Core, item: unknown, options: unknown): PlainYearMonth {
    return PlainYearMonth.made(core, core.yearMonth(item, options, `${NAME}.from`));
  }

  static compare(core: Core, one: unknown, two: unknown): unknown {
    const method = `${NAME}.compare`;
    const left = core.yearMonth(one, undefined, method);
    const right = core.yearMonth(two, undefined, method);
    return core.natives.temporalCall("compare", left, right, undefined, {});
  }

  #call(op: string, other?: object, record: TemporalRecord = {}): object {
    return this.#core.object(
      this.#core.natives.temporalCall(op, this.#value, other, undefined, record),
    );
  }

  with(fields: unknown, options?: unknown): PlainYearMonth {
    const self = PlainYearMonth.receive(this, "with");
    const partial = Core.partial(fields);
    if (partial === undefined)
      throw Core.type("Argument to with() must contain some date/time fields.");
    const calendar = self.#core.calendarId(self.#value);
    const record = self.#core.fields(calendar, partial, { month: true, year: true }, "partial");
    record.overflow = Core.overflow(options, `${NAME}.prototype.with`);
    return PlainYearMonth.made(self.#core, self.#call("with", undefined, record));
  }

  add(duration: unknown, options?: unknown): PlainYearMonth {
    return PlainYearMonth.receive(this, "add").#add("add", duration, options);
  }

  subtract(duration: unknown, options?: unknown): PlainYearMonth {
    return PlainYearMonth.receive(this, "subtract").#add("subtract", duration, options);
  }

  #add(op: string, duration: unknown, options: unknown): PlainYearMonth {
    const other = this.#core.duration(duration);
    const overflow = Core.overflow(options, `${NAME}.prototype.${op}`);
    return PlainYearMonth.made(this.#core, this.#call(op, other, { overflow }));
  }

  until(other: unknown, options?: unknown): Duration {
    return PlainYearMonth.receive(this, "until").#difference("until", other, options);
  }

  since(other: unknown, options?: unknown): Duration {
    return PlainYearMonth.receive(this, "since").#difference("since", other, options);
  }

  #difference(op: string, other: unknown, options: unknown): Duration {
    const method = `${NAME}.prototype.${op}`;
    const target = this.#core.yearMonth(other, undefined, method);
    const mine = this.#core.calendarId(this.#value);
    if (mine !== this.#core.calendarId(target)) {
      throw new RangeError("Mismatched calendars.");
    }
    const settings = Core.difference(options, method);
    return Duration.made(this.#core, this.#call(op, target, settings));
  }

  equals(other: unknown): unknown {
    const self = PlainYearMonth.receive(this, "equals");
    const target = self.#core.yearMonth(other, undefined, `${NAME}.prototype.equals`);
    return self.#core.natives.temporalCall("equals", self.#value, target, undefined, {});
  }

  toLocaleString(locales?: unknown, options?: unknown): unknown {
    const self = PlainYearMonth.receive(this, "toLocaleString");
    return self.#core.localized(
      self,
      locales,
      options,
      "DateTimeFormat",
      "Temporal.PlainYearMonth.prototype.toLocaleString",
    );
  }

  toString(options?: unknown): unknown {
    const self = PlainYearMonth.receive(this, "toString");
    const read = Options.object(options, `${NAME}.prototype.toString`);
    const calendarName = Core.calendarName(read);
    return self.#core.natives.temporalCall("toString", self.#value, undefined, undefined, {
      calendarName,
    });
  }

  toJSON(): unknown {
    const self = PlainYearMonth.receive(this, "toJSON");
    return self.#core.natives.temporalCall("toString", self.#value, undefined, undefined, {});
  }

  valueOf(): never {
    throw new TypeError(
      `Do not use ${NAME}.prototype.valueOf; use ${NAME}.prototype.compare for comparison.`,
    );
  }

  toPlainDate(item: unknown): PlainDate {
    const self = PlainYearMonth.receive(this, "toPlainDate");
    const object = Core.receiver(item);
    if (object === undefined) throw Core.type("year argument must be an object.");
    const calendar = self.#core.calendarId(self.#value);
    const record = self.#core.fields(calendar, object, { day: true }, "none");
    return PlainDate.made(self.#core, self.#call("toPlainDate", undefined, record));
  }
}
