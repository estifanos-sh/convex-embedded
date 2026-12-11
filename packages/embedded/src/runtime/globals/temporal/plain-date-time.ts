import { Options } from "../intl/options";
import { Brand } from "./brand";
import { Core, Made } from "./core";
import { Duration } from "./duration";
import type { TemporalRecord } from "./natives";
import { PlainDate } from "./plain-date";
import { PlainTime } from "./plain-time";
import { ZonedDateTime } from "./zoned-date-time";
import type { Laid } from "../../../../../../docs/spec/runtime/shim.yaml";

const NAME = "Temporal.PlainDateTime";

/** {@link Laid} */
export class PlainDateTime {
  readonly #core: Core;
  readonly #value: object;

  static readonly brand = new Brand<PlainDateTime>("PlainDateTime", "PlainDateTime", (value) =>
    typeof value === "object" && value !== null && #value in value
      ? { self: value, core: value.#core, value: value.#value }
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
      this.#core = context.core;
      this.#value = context.value;
      return;
    }
    this.#core = context;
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
    this.#value = context.natives.temporalMake("PlainDateTime", {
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
    });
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

  #call(op: string, other?: object, record: TemporalRecord = {}): object {
    return this.#core.object(
      this.#core.natives.temporalCall(op, this.#value, other, undefined, record),
    );
  }

  with(fields: unknown, options?: unknown): PlainDateTime {
    const self = PlainDateTime.brand.receive(this, "with");
    const partial = Core.partial(fields);
    if (partial === undefined)
      throw Core.type("Argument to with() must contain some date/time fields.");
    const calendar = self.#core.calendarId(self.#value);
    const record = self.#core.fields(
      calendar,
      partial,
      { day: true, month: true, year: true, time: true },
      "partial",
    );
    record.overflow = Core.overflow(options, `${NAME}.prototype.with`);
    return PlainDateTime.made(self.#core, self.#call("with", undefined, record));
  }

  withCalendar(calendar: unknown): PlainDateTime {
    const self = PlainDateTime.brand.receive(this, "withCalendar");
    const id = self.#core.calendar(calendar);
    return PlainDateTime.made(self.#core, self.#call("withCalendar", undefined, { calendar: id }));
  }

  withPlainTime(time?: unknown): PlainDateTime {
    const self = PlainDateTime.brand.receive(this, "withPlainTime");
    const held =
      time === undefined
        ? undefined
        : self.#core.time(time, undefined, `${NAME}.prototype.withPlainTime`);
    return PlainDateTime.made(self.#core, self.#call("withPlainTime", held));
  }

  add(duration: unknown, options?: unknown): PlainDateTime {
    return PlainDateTime.brand.receive(this, "add").#add("add", duration, options);
  }

  subtract(duration: unknown, options?: unknown): PlainDateTime {
    return PlainDateTime.brand.receive(this, "subtract").#add("subtract", duration, options);
  }

  #add(op: string, duration: unknown, options: unknown): PlainDateTime {
    const other = this.#core.duration(duration);
    const overflow = Core.overflow(options, `${NAME}.prototype.${op}`);
    return PlainDateTime.made(this.#core, this.#call(op, other, { overflow }));
  }

  until(other: unknown, options?: unknown): Duration {
    return PlainDateTime.brand.receive(this, "until").#difference("until", other, options);
  }

  since(other: unknown, options?: unknown): Duration {
    return PlainDateTime.brand.receive(this, "since").#difference("since", other, options);
  }

  #difference(op: string, other: unknown, options: unknown): Duration {
    const method = `${NAME}.prototype.${op}`;
    const target = this.#core.dateTime(other, undefined, method);
    const mine = this.#core.calendarId(this.#value);
    if (mine !== this.#core.calendarId(target)) {
      throw new RangeError("Mismatched calendars.");
    }
    const settings = Core.difference(options, method);
    return Duration.made(this.#core, this.#call(op, target, settings));
  }

  round(roundTo: unknown): PlainDateTime {
    const self = PlainDateTime.brand.receive(this, "round");
    const options = Core.roundTo(
      roundTo,
      `${NAME}.prototype.round`,
      "Must specify a roundTo parameter.",
      "roundTo must be an object.",
    );
    const roundingIncrement = Core.increment(options);
    const roundingMode = Core.mode(options, "halfExpand");
    const smallestUnit = Core.unit(options, "smallestUnit", true) ?? "nanosecond";
    Core.validate(smallestUnit, "time", "day");
    return PlainDateTime.made(
      self.#core,
      self.#call("round", undefined, { roundingIncrement, roundingMode, smallestUnit }),
    );
  }

  equals(other: unknown): unknown {
    const self = PlainDateTime.brand.receive(this, "equals");
    const target = self.#core.dateTime(other, undefined, `${NAME}.prototype.equals`);
    return self.#core.natives.temporalCall("equals", self.#value, target, undefined, {});
  }

  toLocaleString(locales?: unknown, options?: unknown): unknown {
    const self = PlainDateTime.brand.receive(this, "toLocaleString");
    return self.#core.localized(
      self,
      locales,
      options,
      "DateTimeFormat",
      "Temporal.PlainDateTime.prototype.toLocaleString",
    );
  }

  toJSON(): unknown {
    const self = PlainDateTime.brand.receive(this, "toJSON");
    return self.#core.natives.temporalCall("toString", self.#value, undefined, undefined, {});
  }

  toString(options?: unknown): unknown {
    const self = PlainDateTime.brand.receive(this, "toString");
    const read = Options.object(options, "Temporal.DateTime.prototype.toString");
    const calendarName = Core.calendarName(read);
    const record = Core.rounding(read);
    record.calendarName = calendarName;
    return self.#core.natives.temporalCall("toString", self.#value, undefined, undefined, record);
  }

  valueOf(): never {
    throw new TypeError(
      `Do not use ${NAME}.prototype.valueOf; use ${NAME}.prototype.compare for comparison.`,
    );
  }

  toZonedDateTime(timeZone: unknown, options?: unknown): ZonedDateTime {
    const self = PlainDateTime.brand.receive(this, "toZonedDateTime");
    const zone = self.#core.timeZone(timeZone);
    const disambiguation = Core.disambiguation(options, `${NAME}.prototype.toZonedDateTime`);
    return ZonedDateTime.made(
      self.#core,
      self.#call("toZonedDateTime", undefined, { timeZone: zone, disambiguation }),
    );
  }

  toPlainDate(): PlainDate {
    const self = PlainDateTime.brand.receive(this, "toPlainDate");
    return PlainDate.made(self.#core, self.#call("toPlainDate"));
  }

  toPlainTime(): PlainTime {
    const self = PlainDateTime.brand.receive(this, "toPlainTime");
    return PlainTime.made(self.#core, self.#call("toPlainTime"));
  }
}
