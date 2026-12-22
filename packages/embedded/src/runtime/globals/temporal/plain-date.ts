import { Brand } from "./brand";
import { Core } from "./core";
import { Made } from "./made";
import { PlainDateTime } from "./plain-date-time";
import { PlainMonthDay } from "./plain-month-day";
import { PlainYearMonth } from "./plain-year-month";
import { ZonedDateTime } from "./zoned-date-time";
import type { Laid } from "../../../../../../docs/spec/runtime/shim.yaml";

const NAME = "Temporal.PlainDate";

/** {@link Laid} */
export class PlainDate {
  readonly #made: Made;

  static readonly brand = new Brand<PlainDate>(
    "PlainDate",
    "PlainDate",
    (value) =>
      typeof value === "object" && value !== null && #made in value
        ? { self: value, made: value.#made }
        : undefined,
    (core, value) => new PlainDate(new Made(core, value)),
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

  toPlainYearMonth(): PlainYearMonth {
    const self = PlainDate.brand.receive(this, "toPlainYearMonth");
    return PlainYearMonth.brand.made(self.#made.core, self.#made.call("toPlainYearMonth"));
  }

  toPlainMonthDay(): PlainMonthDay {
    const self = PlainDate.brand.receive(this, "toPlainMonthDay");
    return PlainMonthDay.brand.made(self.#made.core, self.#made.call("toPlainMonthDay"));
  }

  with(fields: unknown, options?: unknown): PlainDate {
    const self = PlainDate.brand.receive(this, "with");
    const value = self.#made.with(
      fields,
      options,
      { day: true, month: true, year: true },
      `${NAME}.prototype.with`,
    );
    return PlainDate.brand.made(self.#made.core, value);
  }

  withCalendar(calendar: unknown): PlainDate {
    const self = PlainDate.brand.receive(this, "withCalendar");
    const id = self.#made.core.calendar(calendar);
    return PlainDate.brand.made(
      self.#made.core,
      self.#made.call("withCalendar", undefined, { calendar: id }),
    );
  }

  toPlainDateTime(time?: unknown): PlainDateTime {
    const self = PlainDate.brand.receive(this, "toPlainDateTime");
    const held =
      time === undefined
        ? undefined
        : self.#made.core.time(time, undefined, "Temporal.PlainDate.toPlainDateTime");
    return PlainDateTime.brand.made(self.#made.core, self.#made.call("toPlainDateTime", held));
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
    return ZonedDateTime.brand.made(core, self.#made.call("toZonedDateTime", held, { timeZone }));
  }
}
