import { Builtins } from "../intl/builtins";
import { Options } from "../intl/options";
import { Core, Made } from "./core";
import type { TemporalSlots } from "./fields";
import { Duration } from "./duration";
import { Instant } from "./instant";
import type { TemporalRecord } from "./natives";
import { PlainDate } from "./plain-date";
import { PlainDateTime } from "./plain-date-time";
import { PlainTime } from "./plain-time";

const NAME = "Temporal.ZonedDateTime";

/** `Temporal.ZonedDateTime` (V8's `JSTemporalZonedDateTime`). */
export class ZonedDateTime {
  readonly #core: Core;
  readonly #value: object;

  constructor(
    context: Core | Made,
    epochNanoseconds?: unknown,
    timeZone?: unknown,
    calendar?: unknown,
  ) {
    if (context instanceof Made) {
      this.#core = context.core;
      this.#value = context.value;
      return;
    }
    this.#core = context;
    const ns = Instant.checked(Instant.bigint(epochNanoseconds));
    if (typeof timeZone !== "string") throw Core.type("Time zone must be string");
    const zone = Core.text(context.natives.temporalParse("TimeZoneIdentifier", timeZone, null));
    const id = context.canonical(calendar);
    this.#value = context.natives.temporalMake("ZonedDateTime", {
      ns: ns.toString(),
      timeZone: zone,
      calendar: id,
    });
  }

  /** The value of a `Temporal.ZonedDateTime`. */
  static value(value: unknown): object | undefined {
    return typeof value === "object" && value !== null && #value in value
      ? value.#value
      : undefined;
  }

  /** The ISO fields of a `Temporal.ZonedDateTime`, for `Intl.DateTimeFormat`. */
  static slots(value: unknown): TemporalSlots | undefined {
    return typeof value === "object" && value !== null && #value in value
      ? value.#core.slots("ZonedDateTime", value.#value)
      : undefined;
  }

  static made(core: Core, value: object): ZonedDateTime {
    return new ZonedDateTime(new Made(core, value));
  }

  static receive(value: unknown, method: string): ZonedDateTime {
    if (typeof value === "object" && value !== null && #value in value) return value;
    throw Builtins.incompatible(`${NAME}.prototype.${method}`, value);
  }

  static read(self: unknown, check: string, name: string): unknown {
    const zoned = ZonedDateTime.receive(self, check);
    const value = zoned.#core.natives.temporalGet(zoned.#value, name);
    return name === "epochNanoseconds" ? BigInt(Core.text(value)) : value;
  }

  static from(core: Core, item: unknown, options: unknown): ZonedDateTime {
    return ZonedDateTime.made(core, core.zonedDateTime(item, options, `${NAME}.from`));
  }

  static compare(core: Core, one: unknown, two: unknown): unknown {
    const method = `${NAME}.compare`;
    const left = core.zonedDateTime(one, undefined, method);
    const right = core.zonedDateTime(two, undefined, method);
    return core.natives.temporalCall("compare", left, right, undefined, {});
  }

  #call(op: string, other?: object, record: TemporalRecord = {}): object {
    return this.#core.object(
      this.#core.natives.temporalCall(op, this.#value, other, undefined, record),
    );
  }

  with(fields: unknown, options?: unknown): ZonedDateTime {
    const self = ZonedDateTime.receive(this, "with");
    const method = `${NAME}.prototype.with`;
    const partial = Core.partial(fields);
    if (partial === undefined)
      throw Core.type("Argument to with() must contain some date/time fields.");
    const calendar = self.#core.calendarId(self.#value);
    const record = self.#core.fields(
      calendar,
      partial,
      { day: true, month: true, year: true, time: true, offset: true },
      "partial",
    );
    record.disambiguation = Core.disambiguation(options, method);
    record.offsetOption = Core.offsetOption(options, "prefer", method);
    record.overflow = Core.overflow(options, method);
    return ZonedDateTime.made(self.#core, self.#call("with", undefined, record));
  }

  withCalendar(calendar: unknown): ZonedDateTime {
    const self = ZonedDateTime.receive(this, "withCalendar");
    const id = self.#core.calendar(calendar);
    return ZonedDateTime.made(self.#core, self.#call("withCalendar", undefined, { calendar: id }));
  }

  withPlainTime(time?: unknown): ZonedDateTime {
    const self = ZonedDateTime.receive(this, "withPlainTime");
    const held =
      time === undefined
        ? undefined
        : self.#core.time(time, undefined, `${NAME}.prototype.withPlainTime`);
    return ZonedDateTime.made(self.#core, self.#call("withPlainTime", held));
  }

  withTimeZone(timeZone: unknown): ZonedDateTime {
    const self = ZonedDateTime.receive(this, "withTimeZone");
    const zone = self.#core.timeZone(timeZone);
    return ZonedDateTime.made(
      self.#core,
      self.#call("withTimeZone", undefined, { timeZone: zone }),
    );
  }

  add(duration: unknown, options?: unknown): ZonedDateTime {
    return ZonedDateTime.receive(this, "add").#add("add", duration, options);
  }

  subtract(duration: unknown, options?: unknown): ZonedDateTime {
    return ZonedDateTime.receive(this, "subtract").#add("subtract", duration, options);
  }

  #add(op: string, duration: unknown, options: unknown): ZonedDateTime {
    const other = this.#core.duration(duration);
    const overflow = Core.overflow(options, `${NAME}.prototype.${op}`);
    return ZonedDateTime.made(this.#core, this.#call(op, other, { overflow }));
  }

  until(other: unknown, options?: unknown): Duration {
    return ZonedDateTime.receive(this, "until").#difference("until", other, options);
  }

  since(other: unknown, options?: unknown): Duration {
    return ZonedDateTime.receive(this, "since").#difference("since", other, options);
  }

  #difference(op: string, other: unknown, options: unknown): Duration {
    const method = `${NAME}.prototype.since`;
    const target = this.#core.zonedDateTime(other, undefined, method);
    const mine = this.#core.calendarId(this.#value);
    if (mine !== this.#core.calendarId(target)) {
      throw new RangeError("Mismatched calendars.");
    }
    const settings = Core.difference(options, method);
    return Duration.made(this.#core, this.#call(op, target, settings));
  }

  round(roundTo: unknown): ZonedDateTime {
    const self = ZonedDateTime.receive(this, "round");
    const options = Core.roundTo(
      roundTo,
      "Temporal.PlainDateTime.prototype.round",
      "Must specify a roundTo parameter.",
      "roundTo must be an object.",
    );
    const roundingIncrement = Core.increment(options);
    const roundingMode = Core.mode(options, "halfExpand");
    const smallestUnit = Core.unit(options, "smallestUnit", true) ?? "nanosecond";
    Core.validate(smallestUnit, "time", "day");
    return ZonedDateTime.made(
      self.#core,
      self.#call("round", undefined, { roundingIncrement, roundingMode, smallestUnit }),
    );
  }

  equals(other: unknown): unknown {
    const self = ZonedDateTime.receive(this, "equals");
    const target = self.#core.zonedDateTime(other, undefined, `${NAME}.prototype.equals`);
    return self.#core.natives.temporalCall("equals", self.#value, target, undefined, {});
  }

  toLocaleString(locales?: unknown, options?: unknown): unknown {
    const self = ZonedDateTime.receive(this, "toLocaleString");
    return self.#core.localized(
      self,
      locales,
      options,
      "DateTimeFormat",
      "Temporal.ZonedDateTime.prototype.toLocaleString",
    );
  }

  toString(options?: unknown): unknown {
    const self = ZonedDateTime.receive(this, "toString");
    const read = Options.object(options, `${NAME}.prototype.toString`);
    const record: TemporalRecord = { calendarName: Core.calendarName(read) };
    const digits = Core.digits(read);
    if (digits !== undefined) record.fractionalSecondDigits = digits;
    record.offset = read.string("offset", ["auto", "never"], "auto");
    record.roundingMode = Core.mode(read, "trunc");
    const smallest = Core.unit(read, "smallestUnit", false);
    record.timeZoneName = read.string("timeZoneName", ["auto", "never", "critical"], "auto");
    Core.validate(smallest, "time");
    if (smallest === "hour") throw Core.range("smallestUnit cannot be Hour.");
    if (smallest !== undefined) record.smallestUnit = smallest;
    return self.#core.natives.temporalCall("toString", self.#value, undefined, undefined, record);
  }

  toJSON(): unknown {
    const self = ZonedDateTime.receive(this, "toJSON");
    return self.#core.natives.temporalCall("toString", self.#value, undefined, undefined, {});
  }

  valueOf(): never {
    throw new TypeError(
      `Do not use ${NAME}.prototype.valueOf; use ${NAME}.prototype.compare for comparison.`,
    );
  }

  startOfDay(): ZonedDateTime {
    const self = ZonedDateTime.receive(this, "startOfDay");
    return ZonedDateTime.made(self.#core, self.#call("startOfDay"));
  }

  getTimeZoneTransition(direction: unknown): ZonedDateTime | null {
    const self = ZonedDateTime.receive(this, "getTimeZoneTransition");
    const method = `${NAME}.prototype.getTimeZoneTransition`;
    if (direction === undefined) throw Core.type("Must specify a direction parameter.");
    let options: Options;
    if (typeof direction === "string") {
      options = new Options({ direction }, method);
    } else {
      const object = Core.receiver(direction);
      if (object === undefined) throw Core.type("directionParam must be object or string.");
      options = new Options(object, method);
    }
    const value = options.get("direction");
    const chosen = value === undefined ? "undefined" : Core.string(value);
    if (chosen !== "next" && chosen !== "previous") {
      throw new RangeError(`Value ${chosen} out of range for ${method} options property direction`);
    }
    const next = self.#core.natives.temporalCall("transition", self.#value, undefined, undefined, {
      direction: chosen,
    });
    return next === null ? null : ZonedDateTime.made(self.#core, self.#core.object(next));
  }

  toInstant(): Instant {
    const self = ZonedDateTime.receive(this, "toInstant");
    return Instant.made(self.#core, self.#call("toInstant"));
  }

  toPlainDate(): PlainDate {
    const self = ZonedDateTime.receive(this, "toPlainDate");
    return PlainDate.made(self.#core, self.#call("toPlainDate"));
  }

  toPlainTime(): PlainTime {
    const self = ZonedDateTime.receive(this, "toPlainTime");
    return PlainTime.made(self.#core, self.#call("toPlainTime"));
  }

  toPlainDateTime(): PlainDateTime {
    const self = ZonedDateTime.receive(this, "toPlainDateTime");
    return PlainDateTime.made(self.#core, self.#call("toPlainDateTime"));
  }
}
