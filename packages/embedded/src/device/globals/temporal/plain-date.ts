import { Builtins } from "../intl/builtins";
import { Options } from "../intl/options";
import { Core, Made } from "./core";
import type { TemporalSlots } from "./fields";
import { Duration } from "./duration";
import { PlainDateTime } from "./plain-date-time";
import { PlainMonthDay } from "./plain-month-day";
import { PlainYearMonth } from "./plain-year-month";
import { ZonedDateTime } from "./zoned-date-time";

const NAME = "Temporal.PlainDate";

/** `Temporal.PlainDate` (V8's `JSTemporalPlainDate`). */
export class PlainDate {
  readonly #core: Core;
  readonly #value: object;

  constructor(
    context: Core | Made,
    isoYear?: unknown,
    isoMonth?: unknown,
    isoDay?: unknown,
    calendar?: unknown,
  ) {
    if (context instanceof Made) {
      this.#core = context.core;
      this.#value = context.value;
      return;
    }
    this.#core = context;
    const year = Core.truncation(isoYear);
    const month = Core.truncation(isoMonth);
    const day = Core.truncation(isoDay);
    const id = context.canonical(calendar);
    if (!PlainDate.iso(year, month, day)) throw Core.range("Invalid ISO date.");
    this.#value = context.natives.temporalMake("PlainDate", { year, month, day, calendar: id });
  }

  /** V8's `IsValidIsoDate`. */
  static iso(year: number, month: number, day: number): boolean {
    if (month < 1 || month > 12 || year < -(2 ** 31) || year >= 2 ** 31) return false;
    const leap = year % 4 === 0 && (year % 100 !== 0 || year % 400 === 0);
    const days = [31, leap ? 29 : 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][month - 1] ?? 0;
    return day >= 1 && day <= days;
  }

  /** The value of a `Temporal.PlainDate`. */
  static value(value: unknown): object | undefined {
    return typeof value === "object" && value !== null && #value in value
      ? value.#value
      : undefined;
  }

  /** The ISO fields of a `Temporal.PlainDate`, for `Intl.DateTimeFormat`. */
  static slots(value: unknown): TemporalSlots | undefined {
    return typeof value === "object" && value !== null && #value in value
      ? value.#core.slots("PlainDate", value.#value)
      : undefined;
  }

  static made(core: Core, value: object): PlainDate {
    return new PlainDate(new Made(core, value));
  }

  static receive(value: unknown, method: string): PlainDate {
    if (typeof value === "object" && value !== null && #value in value) return value;
    throw Builtins.incompatible(`${NAME}.prototype.${method}`, value);
  }

  static read(self: unknown, check: string, name: string): unknown {
    const date = PlainDate.receive(self, check);
    return date.#core.natives.temporalGet(date.#value, name);
  }

  static from(core: Core, item: unknown, options: unknown): PlainDate {
    return PlainDate.made(core, core.date(item, options, `${NAME}.from`));
  }

  static compare(core: Core, one: unknown, two: unknown): unknown {
    const method = `${NAME}.compare`;
    const left = core.date(one, undefined, method);
    const right = core.date(two, undefined, method);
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

  toPlainYearMonth(): PlainYearMonth {
    const self = PlainDate.receive(this, "toPlainYearMonth");
    return PlainYearMonth.made(self.#core, self.#call("toPlainYearMonth"));
  }

  toPlainMonthDay(): PlainMonthDay {
    const self = PlainDate.receive(this, "toPlainMonthDay");
    return PlainMonthDay.made(self.#core, self.#call("toPlainMonthDay"));
  }

  add(duration: unknown, options?: unknown): PlainDate {
    return PlainDate.receive(this, "add").#add("add", duration, options);
  }

  subtract(duration: unknown, options?: unknown): PlainDate {
    return PlainDate.receive(this, "subtract").#add("subtract", duration, options);
  }

  #add(op: string, duration: unknown, options: unknown): PlainDate {
    const method = `${NAME}.prototype.${op}`;
    const other = this.#core.duration(duration);
    const overflow = Core.overflow(options, method);
    return PlainDate.made(this.#core, this.#call(op, other, { overflow }));
  }

  with(fields: unknown, options?: unknown): PlainDate {
    const self = PlainDate.receive(this, "with");
    const method = `${NAME}.prototype.with`;
    const partial = Core.partial(fields);
    if (partial === undefined)
      throw Core.type("Argument to with() must contain some date/time fields.");
    const calendar = self.#core.calendarId(self.#value);
    const record = self.#core.fields(
      calendar,
      partial,
      { day: true, month: true, year: true },
      "partial",
    );
    record.overflow = Core.overflow(options, method);
    return PlainDate.made(self.#core, self.#call("with", undefined, record));
  }

  withCalendar(calendar: unknown): PlainDate {
    const self = PlainDate.receive(this, "withCalendar");
    const id = self.#core.calendar(calendar);
    return PlainDate.made(self.#core, self.#call("withCalendar", undefined, { calendar: id }));
  }

  until(other: unknown, options?: unknown): Duration {
    return PlainDate.receive(this, "until").#difference("until", other, options);
  }

  since(other: unknown, options?: unknown): Duration {
    return PlainDate.receive(this, "since").#difference("since", other, options);
  }

  #difference(op: string, other: unknown, options: unknown): Duration {
    const method = `${NAME}.prototype.${op}`;
    const target = this.#core.date(other, undefined, method);
    const mine = this.#core.calendarId(this.#value);
    if (mine !== this.#core.calendarId(target)) {
      throw new RangeError("Mismatched calendars.");
    }
    const settings = Core.difference(options, method);
    return Duration.made(this.#core, this.#call(op, target, settings));
  }

  equals(other: unknown): unknown {
    const self = PlainDate.receive(this, "equals");
    const target = self.#core.date(other, undefined, `${NAME}.prototype.equals`);
    return self.#core.natives.temporalCall("equals", self.#value, target, undefined, {});
  }

  toPlainDateTime(time?: unknown): PlainDateTime {
    const self = PlainDate.receive(this, "toPlainDateTime");
    const held =
      time === undefined
        ? undefined
        : self.#core.time(time, undefined, "Temporal.PlainDate.toPlainDateTime");
    return PlainDateTime.made(self.#core, self.#call("toPlainDateTime", held));
  }

  toZonedDateTime(item: unknown): ZonedDateTime {
    const self = PlainDate.receive(this, "toZonedDateTime");
    const core = self.#core;
    let timeZone: string;
    let time: unknown;
    const object = Core.receiver(item);
    if (object !== undefined) {
      const zone: unknown = Reflect.get(object, "timeZone");
      if (zone === undefined) {
        timeZone = core.timeZone(object);
      } else {
        timeZone = core.timeZone(zone);
        time = Reflect.get(object, "plainTime");
      }
    } else {
      timeZone = core.timeZone(item);
    }
    const held =
      time === undefined
        ? undefined
        : core.time(time, undefined, "Temporal.PlainDate.toZonedDateTime");
    return ZonedDateTime.made(core, self.#call("toZonedDateTime", held, { timeZone }));
  }

  toString(options?: unknown): unknown {
    const self = PlainDate.receive(this, "toString");
    const read = Options.object(options, `${NAME}.prototype.toString`);
    const calendarName = Core.calendarName(read);
    return self.#core.natives.temporalCall("toString", self.#value, undefined, undefined, {
      calendarName,
    });
  }

  toLocaleString(locales?: unknown, options?: unknown): unknown {
    const self = PlainDate.receive(this, "toLocaleString");
    return self.#core.localized(
      self,
      locales,
      options,
      "DateTimeFormat",
      "Temporal.PlainDate.prototype.toLocaleString",
    );
  }

  toJSON(): unknown {
    const self = PlainDate.receive(this, "toJSON");
    return self.#core.natives.temporalCall("toString", self.#value, undefined, undefined, {});
  }

  valueOf(): never {
    throw new TypeError(
      `Do not use ${NAME}.prototype.valueOf; use ${NAME}.prototype.compare for comparison.`,
    );
  }
}
