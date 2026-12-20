import { Options } from "../intl/options";
import { Brand } from "./brand";
import { Core } from "./core";
import { Made } from "./made";
import { Duration } from "./duration";
import { Instant } from "./instant";
import type { TemporalRecord } from "./natives";
import { PlainDate } from "./plain-date";
import { PlainDateTime } from "./plain-date-time";
import { PlainTime } from "./plain-time";
import type { Laid } from "../../../../../../docs/spec/runtime/shim.yaml";

const NAME = "Temporal.ZonedDateTime";

/** {@link Laid} */
export class ZonedDateTime {
  readonly #made: Made;

  static readonly brand = new Brand<ZonedDateTime>("ZonedDateTime", "ZonedDateTime", (value) =>
    typeof value === "object" && value !== null && #made in value
      ? { self: value, core: value.#made.core, value: value.#made.value }
      : undefined,
  );

  constructor(
    context: Core | Made,
    epochNanoseconds?: unknown,
    timeZone?: unknown,
    calendar?: unknown,
  ) {
    if (context instanceof Made) {
      this.#made = context;
      return;
    }
    const ns = Instant.checked(Instant.bigint(epochNanoseconds));
    if (typeof timeZone !== "string") throw Core.type("Time zone must be string");
    const zone = Core.text(context.natives.temporalParse("TimeZoneIdentifier", timeZone, null));
    const id = context.canonical(calendar);
    this.#made = new Made(
      context,
      context.natives.temporalMake("ZonedDateTime", {
        ns: ns.toString(),
        timeZone: zone,
        calendar: id,
      }),
    );
  }

  static made(core: Core, value: object): ZonedDateTime {
    return new ZonedDateTime(new Made(core, value));
  }

  static read(self: unknown, check: string, name: string): unknown {
    const value = ZonedDateTime.brand.read(self, check, name);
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

  with(fields: unknown, options?: unknown): ZonedDateTime {
    const self = ZonedDateTime.brand.receive(this, "with");
    const method = `${NAME}.prototype.with`;
    const wanted = { day: true, month: true, year: true, time: true, offset: true };
    const record = self.#made.partial(fields, wanted);
    record.disambiguation = Core.disambiguation(options, method);
    record.offsetOption = Core.offsetOption(options, "prefer", method);
    record.overflow = Core.overflow(options, method);
    return ZonedDateTime.made(self.#made.core, self.#made.call("with", undefined, record));
  }

  withCalendar(calendar: unknown): ZonedDateTime {
    const self = ZonedDateTime.brand.receive(this, "withCalendar");
    const id = self.#made.core.calendar(calendar);
    return ZonedDateTime.made(
      self.#made.core,
      self.#made.call("withCalendar", undefined, { calendar: id }),
    );
  }

  withPlainTime(time?: unknown): ZonedDateTime {
    const self = ZonedDateTime.brand.receive(this, "withPlainTime");
    const held =
      time === undefined
        ? undefined
        : self.#made.core.time(time, undefined, `${NAME}.prototype.withPlainTime`);
    return ZonedDateTime.made(self.#made.core, self.#made.call("withPlainTime", held));
  }

  withTimeZone(timeZone: unknown): ZonedDateTime {
    const self = ZonedDateTime.brand.receive(this, "withTimeZone");
    const zone = self.#made.core.timeZone(timeZone);
    return ZonedDateTime.made(
      self.#made.core,
      self.#made.call("withTimeZone", undefined, { timeZone: zone }),
    );
  }

  add(duration: unknown, options?: unknown): ZonedDateTime {
    return ZonedDateTime.brand.receive(this, "add").#add("add", duration, options);
  }

  subtract(duration: unknown, options?: unknown): ZonedDateTime {
    return ZonedDateTime.brand.receive(this, "subtract").#add("subtract", duration, options);
  }

  #add(op: string, duration: unknown, options: unknown): ZonedDateTime {
    const method = `${NAME}.prototype.${op}`;
    return ZonedDateTime.made(this.#made.core, this.#made.added(op, duration, options, method));
  }

  until(other: unknown, options?: unknown): Duration {
    return ZonedDateTime.brand.receive(this, "until").#difference("until", other, options);
  }

  since(other: unknown, options?: unknown): Duration {
    return ZonedDateTime.brand.receive(this, "since").#difference("since", other, options);
  }

  #difference(op: string, other: unknown, options: unknown): Duration {
    const method = `${NAME}.prototype.since`;
    const target = this.#made.core.zonedDateTime(other, undefined, method);
    return Duration.made(
      this.#made.core,
      this.#made.calendarDifference(op, target, options, method),
    );
  }

  round(roundTo: unknown): ZonedDateTime {
    const self = ZonedDateTime.brand.receive(this, "round");
    return ZonedDateTime.made(
      self.#made.core,
      self.#made.rounded(roundTo, "Temporal.PlainDateTime.prototype.round", "day"),
    );
  }

  equals(other: unknown): unknown {
    const self = ZonedDateTime.brand.receive(this, "equals");
    const method = `${NAME}.prototype.equals`;
    return self.#made.ask("equals", self.#made.core.zonedDateTime(other, undefined, method));
  }

  toLocaleString(locales?: unknown, options?: unknown): unknown {
    return ZonedDateTime.brand
      .receive(this, "toLocaleString")
      .#made.localized(this, locales, options, NAME);
  }

  toString(options?: unknown): unknown {
    const self = ZonedDateTime.brand.receive(this, "toString");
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
    return self.#made.core.natives.temporalCall(
      "toString",
      self.#made.value,
      undefined,
      undefined,
      record,
    );
  }

  toJSON(): unknown {
    return ZonedDateTime.brand.receive(this, "toJSON").#made.json();
  }

  valueOf(): never {
    throw Made.unordered(NAME);
  }

  startOfDay(): ZonedDateTime {
    const self = ZonedDateTime.brand.receive(this, "startOfDay");
    return ZonedDateTime.made(self.#made.core, self.#made.call("startOfDay"));
  }

  getTimeZoneTransition(direction: unknown): ZonedDateTime | null {
    const self = ZonedDateTime.brand.receive(this, "getTimeZoneTransition");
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
    const next = self.#made.core.natives.temporalCall(
      "transition",
      self.#made.value,
      undefined,
      undefined,
      {
        direction: chosen,
      },
    );
    return next === null ? null : ZonedDateTime.made(self.#made.core, self.#made.core.object(next));
  }

  toInstant(): Instant {
    const self = ZonedDateTime.brand.receive(this, "toInstant");
    return Instant.made(self.#made.core, self.#made.call("toInstant"));
  }

  toPlainDate(): PlainDate {
    const self = ZonedDateTime.brand.receive(this, "toPlainDate");
    return PlainDate.made(self.#made.core, self.#made.call("toPlainDate"));
  }

  toPlainTime(): PlainTime {
    const self = ZonedDateTime.brand.receive(this, "toPlainTime");
    return PlainTime.made(self.#made.core, self.#made.call("toPlainTime"));
  }

  toPlainDateTime(): PlainDateTime {
    const self = ZonedDateTime.brand.receive(this, "toPlainDateTime");
    return PlainDateTime.made(self.#made.core, self.#made.call("toPlainDateTime"));
  }
}
