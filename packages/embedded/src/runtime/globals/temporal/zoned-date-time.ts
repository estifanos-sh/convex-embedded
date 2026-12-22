import { Options } from "../intl/options";
import { Brand } from "./brand";
import { Core } from "./core";
import { Made } from "./made";
import type { Duration } from "./duration";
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

  static readonly brand = new Brand<ZonedDateTime>(
    "ZonedDateTime",
    "ZonedDateTime",
    (value) =>
      typeof value === "object" && value !== null && #made in value
        ? { self: value, made: value.#made }
        : undefined,
    (core, value) => new ZonedDateTime(new Made(core, value)),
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

  static read(self: unknown, check: string, name: string): unknown {
    const value = ZonedDateTime.brand.read(self, check, name);
    return name === "epochNanoseconds" ? BigInt(Core.text(value)) : value;
  }

  with(fields: unknown, options?: unknown): ZonedDateTime {
    const self = ZonedDateTime.brand.receive(this, "with");
    const method = `${NAME}.prototype.with`;
    const wanted = { day: true, month: true, year: true, time: true, offset: true };
    const record = self.#made.partial(fields, wanted);
    record.disambiguation = Core.disambiguation(options, method);
    record.offsetOption = Core.offsetOption(options, "prefer", method);
    record.overflow = Core.overflow(options, method);
    return ZonedDateTime.brand.made(self.#made.core, self.#made.call("with", undefined, record));
  }

  withCalendar(calendar: unknown): ZonedDateTime {
    const self = ZonedDateTime.brand.receive(this, "withCalendar");
    const id = self.#made.core.calendar(calendar);
    return ZonedDateTime.brand.made(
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
    return ZonedDateTime.brand.made(self.#made.core, self.#made.call("withPlainTime", held));
  }

  withTimeZone(timeZone: unknown): ZonedDateTime {
    const self = ZonedDateTime.brand.receive(this, "withTimeZone");
    const zone = self.#made.core.timeZone(timeZone);
    return ZonedDateTime.brand.made(
      self.#made.core,
      self.#made.call("withTimeZone", undefined, { timeZone: zone }),
    );
  }

  until(other: unknown, options?: unknown): Duration {
    return ZonedDateTime.brand.differ(this, "until", other, options, "since");
  }

  round(roundTo: unknown): ZonedDateTime {
    const self = ZonedDateTime.brand.receive(this, "round");
    return ZonedDateTime.brand.made(
      self.#made.core,
      self.#made.rounded(roundTo, "Temporal.PlainDateTime.prototype.round", "day"),
    );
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

  startOfDay(): ZonedDateTime {
    const self = ZonedDateTime.brand.receive(this, "startOfDay");
    return ZonedDateTime.brand.made(self.#made.core, self.#made.call("startOfDay"));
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
    return next === null
      ? null
      : ZonedDateTime.brand.made(self.#made.core, self.#made.core.object(next));
  }

  toInstant(): Instant {
    const self = ZonedDateTime.brand.receive(this, "toInstant");
    return Instant.brand.made(self.#made.core, self.#made.call("toInstant"));
  }

  toPlainDate(): PlainDate {
    const self = ZonedDateTime.brand.receive(this, "toPlainDate");
    return PlainDate.brand.made(self.#made.core, self.#made.call("toPlainDate"));
  }

  toPlainTime(): PlainTime {
    const self = ZonedDateTime.brand.receive(this, "toPlainTime");
    return PlainTime.brand.made(self.#made.core, self.#made.call("toPlainTime"));
  }

  toPlainDateTime(): PlainDateTime {
    const self = ZonedDateTime.brand.receive(this, "toPlainDateTime");
    return PlainDateTime.brand.made(self.#made.core, self.#made.call("toPlainDateTime"));
  }
}
