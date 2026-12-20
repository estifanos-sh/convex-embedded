import { Options } from "../intl/options";
import { Brand } from "./brand";
import { Core } from "./core";
import { Made } from "./made";
import { Duration } from "./duration";
import { PlainDate } from "./plain-date";
import { PlainTime } from "./plain-time";
import { ZonedDateTime } from "./zoned-date-time";
import type { Laid } from "../../../../../../docs/spec/runtime/shim.yaml";

const NAME = "Temporal.PlainDateTime";

/** {@link Laid} */
export class PlainDateTime {
  readonly #made: Made;

  static readonly brand = new Brand<PlainDateTime>("PlainDateTime", "PlainDateTime", (value) =>
    typeof value === "object" && value !== null && #made in value
      ? { self: value, core: value.#made.core, value: value.#made.value }
      : undefined,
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

  static made(core: Core, value: object): PlainDateTime {
    return new PlainDateTime(new Made(core, value));
  }

  static from(core: Core, item: unknown, options: unknown): PlainDateTime {
    return PlainDateTime.made(core, core.dateTime(item, options, `${NAME}.from`));
  }

  static compare(core: Core, one: unknown, two: unknown): unknown {
    const method = `${NAME}.compare`;
    const left = core.dateTime(one, undefined, method);
    const right = core.dateTime(two, undefined, method);
    return core.natives.temporalCall("compare", left, right, undefined, {});
  }

  with(fields: unknown, options?: unknown): PlainDateTime {
    const self = PlainDateTime.brand.receive(this, "with");
    const value = self.#made.with(
      fields,
      options,
      { day: true, month: true, year: true, time: true },
      `${NAME}.prototype.with`,
    );
    return PlainDateTime.made(self.#made.core, value);
  }

  withCalendar(calendar: unknown): PlainDateTime {
    const self = PlainDateTime.brand.receive(this, "withCalendar");
    const id = self.#made.core.calendar(calendar);
    return PlainDateTime.made(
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
    return PlainDateTime.made(self.#made.core, self.#made.call("withPlainTime", held));
  }

  add(duration: unknown, options?: unknown): PlainDateTime {
    return PlainDateTime.brand.receive(this, "add").#add("add", duration, options);
  }

  subtract(duration: unknown, options?: unknown): PlainDateTime {
    return PlainDateTime.brand.receive(this, "subtract").#add("subtract", duration, options);
  }

  #add(op: string, duration: unknown, options: unknown): PlainDateTime {
    const method = `${NAME}.prototype.${op}`;
    return PlainDateTime.made(this.#made.core, this.#made.added(op, duration, options, method));
  }

  until(other: unknown, options?: unknown): Duration {
    return PlainDateTime.brand.receive(this, "until").#difference("until", other, options);
  }

  since(other: unknown, options?: unknown): Duration {
    return PlainDateTime.brand.receive(this, "since").#difference("since", other, options);
  }

  #difference(op: string, other: unknown, options: unknown): Duration {
    const method = `${NAME}.prototype.${op}`;
    const target = this.#made.core.dateTime(other, undefined, method);
    return Duration.made(
      this.#made.core,
      this.#made.calendarDifference(op, target, options, method),
    );
  }

  round(roundTo: unknown): PlainDateTime {
    const self = PlainDateTime.brand.receive(this, "round");
    return PlainDateTime.made(
      self.#made.core,
      self.#made.rounded(roundTo, `${NAME}.prototype.round`, "day"),
    );
  }

  equals(other: unknown): unknown {
    const self = PlainDateTime.brand.receive(this, "equals");
    const method = `${NAME}.prototype.equals`;
    return self.#made.ask("equals", self.#made.core.dateTime(other, undefined, method));
  }

  toLocaleString(locales?: unknown, options?: unknown): unknown {
    return PlainDateTime.brand
      .receive(this, "toLocaleString")
      .#made.localized(this, locales, options, NAME);
  }

  toJSON(): unknown {
    return PlainDateTime.brand.receive(this, "toJSON").#made.json();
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

  valueOf(): never {
    throw Made.unordered(NAME);
  }

  toZonedDateTime(timeZone: unknown, options?: unknown): ZonedDateTime {
    const self = PlainDateTime.brand.receive(this, "toZonedDateTime");
    const zone = self.#made.core.timeZone(timeZone);
    const disambiguation = Core.disambiguation(options, `${NAME}.prototype.toZonedDateTime`);
    return ZonedDateTime.made(
      self.#made.core,
      self.#made.call("toZonedDateTime", undefined, { timeZone: zone, disambiguation }),
    );
  }

  toPlainDate(): PlainDate {
    const self = PlainDateTime.brand.receive(this, "toPlainDate");
    return PlainDate.made(self.#made.core, self.#made.call("toPlainDate"));
  }

  toPlainTime(): PlainTime {
    const self = PlainDateTime.brand.receive(this, "toPlainTime");
    return PlainTime.made(self.#made.core, self.#made.call("toPlainTime"));
  }
}
