import { Brand } from "./brand";
import { Core } from "./core";
import { Made } from "./made";
import { Duration } from "./duration";
import { PlainDateTime } from "./plain-date-time";
import { PlainMonthDay } from "./plain-month-day";
import { PlainYearMonth } from "./plain-year-month";
import { ZonedDateTime } from "./zoned-date-time";
import type { Laid } from "../../../../../../docs/spec/runtime/shim.yaml";

const NAME = "Temporal.PlainDate";

/** {@link Laid} */
export class PlainDate {
  readonly #made: Made;

  static readonly brand = new Brand<PlainDate>("PlainDate", "PlainDate", (value) =>
    typeof value === "object" && value !== null && #made in value
      ? { self: value, core: value.#made.core, value: value.#made.value }
      : undefined,
  );

  constructor(
    context: Core | Made,
    isoYear?: unknown,
    isoMonth?: unknown,
    isoDay?: unknown,
    calendar?: unknown,
  ) {
    if (context instanceof Made) {
      this.#made = context;
      return;
    }
    const year = Core.truncation(isoYear);
    const month = Core.truncation(isoMonth);
    const day = Core.truncation(isoDay);
    const id = context.canonical(calendar);
    if (!PlainDate.iso(year, month, day)) throw Core.range("Invalid ISO date.");
    this.#made = new Made(
      context,
      context.natives.temporalMake("PlainDate", { year, month, day, calendar: id }),
    );
  }

  /** {@link Laid} */
  static iso(year: number, month: number, day: number): boolean {
    if (month < 1 || month > 12 || year < -(2 ** 31) || year >= 2 ** 31) return false;
    const leap = year % 4 === 0 && (year % 100 !== 0 || year % 400 === 0);
    const days = [31, leap ? 29 : 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][month - 1] ?? 0;
    return day >= 1 && day <= days;
  }

  static made(core: Core, value: object): PlainDate {
    return new PlainDate(new Made(core, value));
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

  toPlainYearMonth(): PlainYearMonth {
    const self = PlainDate.brand.receive(this, "toPlainYearMonth");
    return PlainYearMonth.made(self.#made.core, self.#made.call("toPlainYearMonth"));
  }

  toPlainMonthDay(): PlainMonthDay {
    const self = PlainDate.brand.receive(this, "toPlainMonthDay");
    return PlainMonthDay.made(self.#made.core, self.#made.call("toPlainMonthDay"));
  }

  add(duration: unknown, options?: unknown): PlainDate {
    return PlainDate.brand.receive(this, "add").#add("add", duration, options);
  }

  subtract(duration: unknown, options?: unknown): PlainDate {
    return PlainDate.brand.receive(this, "subtract").#add("subtract", duration, options);
  }

  #add(op: string, duration: unknown, options: unknown): PlainDate {
    const method = `${NAME}.prototype.${op}`;
    return PlainDate.made(this.#made.core, this.#made.added(op, duration, options, method));
  }

  with(fields: unknown, options?: unknown): PlainDate {
    const self = PlainDate.brand.receive(this, "with");
    const value = self.#made.with(
      fields,
      options,
      { day: true, month: true, year: true },
      `${NAME}.prototype.with`,
    );
    return PlainDate.made(self.#made.core, value);
  }

  withCalendar(calendar: unknown): PlainDate {
    const self = PlainDate.brand.receive(this, "withCalendar");
    const id = self.#made.core.calendar(calendar);
    return PlainDate.made(
      self.#made.core,
      self.#made.call("withCalendar", undefined, { calendar: id }),
    );
  }

  until(other: unknown, options?: unknown): Duration {
    return PlainDate.brand.receive(this, "until").#difference("until", other, options);
  }

  since(other: unknown, options?: unknown): Duration {
    return PlainDate.brand.receive(this, "since").#difference("since", other, options);
  }

  #difference(op: string, other: unknown, options: unknown): Duration {
    const method = `${NAME}.prototype.${op}`;
    const target = this.#made.core.date(other, undefined, method);
    return Duration.made(
      this.#made.core,
      this.#made.calendarDifference(op, target, options, method),
    );
  }

  equals(other: unknown): unknown {
    const self = PlainDate.brand.receive(this, "equals");
    const method = `${NAME}.prototype.equals`;
    return self.#made.ask("equals", self.#made.core.date(other, undefined, method));
  }

  toPlainDateTime(time?: unknown): PlainDateTime {
    const self = PlainDate.brand.receive(this, "toPlainDateTime");
    const held =
      time === undefined
        ? undefined
        : self.#made.core.time(time, undefined, "Temporal.PlainDate.toPlainDateTime");
    return PlainDateTime.made(self.#made.core, self.#made.call("toPlainDateTime", held));
  }

  toZonedDateTime(item: unknown): ZonedDateTime {
    const self = PlainDate.brand.receive(this, "toZonedDateTime");
    const core = self.#made.core;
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
    return ZonedDateTime.made(core, self.#made.call("toZonedDateTime", held, { timeZone }));
  }

  toString(options?: unknown): unknown {
    const self = PlainDate.brand.receive(this, "toString");
    return self.#made.named(options, `${NAME}.prototype.toString`);
  }

  toLocaleString(locales?: unknown, options?: unknown): unknown {
    return PlainDate.brand
      .receive(this, "toLocaleString")
      .#made.localized(this, locales, options, NAME);
  }

  toJSON(): unknown {
    return PlainDate.brand.receive(this, "toJSON").#made.json();
  }

  valueOf(): never {
    throw Made.unordered(NAME);
  }
}
