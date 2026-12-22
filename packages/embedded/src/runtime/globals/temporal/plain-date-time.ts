import { Options } from "../intl/options";
import { Brand } from "./brand";
import { Core } from "./core";
import { Made } from "./made";
import { PlainDate } from "./plain-date";
import { PlainTime } from "./plain-time";
import { ZonedDateTime } from "./zoned-date-time";
import type { Laid } from "../../../../../../docs/spec/runtime/shim.yaml";

const NAME = "Temporal.PlainDateTime";

/** {@link Laid} */
export class PlainDateTime {
  readonly #made: Made;

  static readonly brand = new Brand<PlainDateTime>(
    "PlainDateTime",
    "PlainDateTime",
    (value) =>
      typeof value === "object" && value !== null && #made in value
        ? { self: value, made: value.#made }
        : undefined,
    (core, value) => new PlainDateTime(new Made(core, value)),
  );

  constructor(
    context: Core | Made,
    isoYear?: unknown,
    isoMonth?: unknown,
    isoDay?: unknown,
    hour?: unknown,
    minute?: unknown,
    second?: unknown,
    millisecond?: unknown,
    microsecond?: unknown,
    nanosecond?: unknown,
    calendar?: unknown,
  ) {
    if (context instanceof Made) {
      this.#made = context;
      return;
    }
    const year = Core.truncation(isoYear);
    const month = Core.truncation(isoMonth);
    const day = Core.truncation(isoDay);
    const time = [hour, minute, second, millisecond, microsecond, nanosecond].map((value) =>
      Core.truncationOrZero(value),
    );
    const id = context.canonical(calendar);
    if (!PlainDate.iso(year, month, day)) throw Core.range("Invalid ISO date.");
    if (!PlainTime.valid(time)) throw Core.range("Invalid time");
    const [h = 0, mi = 0, s = 0, ms = 0, us = 0, ns = 0] = time;
    this.#made = new Made(
      context,
      context.natives.temporalMake("PlainDateTime", {
        year,
        month,
        day,
        hour: h,
        minute: mi,
        second: s,
        millisecond: ms,
        microsecond: us,
        nanosecond: ns,
        calendar: id,
      }),
    );
  }

  with(fields: unknown, options?: unknown): PlainDateTime {
    const self = PlainDateTime.brand.receive(this, "with");
    const value = self.#made.with(
      fields,
      options,
      { day: true, month: true, year: true, time: true },
      `${NAME}.prototype.with`,
    );
    return PlainDateTime.brand.made(self.#made.core, value);
  }

  withCalendar(calendar: unknown): PlainDateTime {
    const self = PlainDateTime.brand.receive(this, "withCalendar");
    const id = self.#made.core.calendar(calendar);
    return PlainDateTime.brand.made(
      self.#made.core,
      self.#made.call("withCalendar", undefined, { calendar: id }),
    );
  }

  withPlainTime(time?: unknown): PlainDateTime {
    const self = PlainDateTime.brand.receive(this, "withPlainTime");
    const held =
      time === undefined
        ? undefined
        : self.#made.core.time(time, undefined, `${NAME}.prototype.withPlainTime`);
    return PlainDateTime.brand.made(self.#made.core, self.#made.call("withPlainTime", held));
  }

  round(roundTo: unknown): PlainDateTime {
    const self = PlainDateTime.brand.receive(this, "round");
    return PlainDateTime.brand.made(
      self.#made.core,
      self.#made.rounded(roundTo, `${NAME}.prototype.round`, "day"),
    );
  }

  toString(options?: unknown): unknown {
    const self = PlainDateTime.brand.receive(this, "toString");
    const read = Options.object(options, "Temporal.DateTime.prototype.toString");
    const calendarName = Core.calendarName(read);
    const record = Core.rounding(read);
    record.calendarName = calendarName;
    return self.#made.core.natives.temporalCall(
      "toString",
      self.#made.value,
      undefined,
      undefined,
      record,
    );
  }

  toZonedDateTime(timeZone: unknown, options?: unknown): ZonedDateTime {
    const self = PlainDateTime.brand.receive(this, "toZonedDateTime");
    const zone = self.#made.core.timeZone(timeZone);
    const disambiguation = Core.disambiguation(options, `${NAME}.prototype.toZonedDateTime`);
    return ZonedDateTime.brand.made(
      self.#made.core,
      self.#made.call("toZonedDateTime", undefined, { timeZone: zone, disambiguation }),
    );
  }

  toPlainDate(): PlainDate {
    const self = PlainDateTime.brand.receive(this, "toPlainDate");
    return PlainDate.brand.made(self.#made.core, self.#made.call("toPlainDate"));
  }

  toPlainTime(): PlainTime {
    const self = PlainDateTime.brand.receive(this, "toPlainTime");
    return PlainTime.brand.made(self.#made.core, self.#made.call("toPlainTime"));
  }
}
