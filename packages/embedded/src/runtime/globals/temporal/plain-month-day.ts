import { Options } from "../intl/options";
import { Brand } from "./brand";
import { Core, Made } from "./core";
import type { TemporalRecord } from "./natives";
import { PlainDate } from "./plain-date";
import type { Laid } from "../../../../../../docs/spec/runtime/shim.yaml";

const NAME = "Temporal.PlainMonthDay";

/** {@link Laid} */
export class PlainMonthDay {
  readonly #core: Core;
  readonly #value: object;

  static readonly brand = new Brand<PlainMonthDay>("PlainMonthDay", "PlainMonthDay", (value) =>
    typeof value === "object" && value !== null && #value in value
      ? { self: value, core: value.#core, value: value.#value }
      : undefined,
  );

  constructor(
    context: Core | Made,
    isoMonth?: unknown,
    isoDay?: unknown,
    calendar?: unknown,
    referenceIsoYear?: unknown,
  ) {
    if (context instanceof Made) {
      this.#core = context.core;
      this.#value = context.value;
      return;
    }
    this.#core = context;
    const month = Core.truncation(isoMonth);
    const day = Core.truncation(isoDay);
    const id = context.canonical(calendar);
    const year = referenceIsoYear === undefined ? 1972 : Core.truncation(referenceIsoYear);
    if (!PlainDate.iso(year, month, day)) throw Core.range("Invalid ISO date.");
    this.#value = context.natives.temporalMake("PlainMonthDay", { year, month, day, calendar: id });
  }

  static made(core: Core, value: object): PlainMonthDay {
    return new PlainMonthDay(new Made(core, value));
  }

  static from(core: Core, item: unknown, options: unknown): PlainMonthDay {
    return PlainMonthDay.made(core, core.monthDay(item, options, `${NAME}.from`));
  }

  #call(op: string, other?: object, record: TemporalRecord = {}): object {
    return this.#core.object(
      this.#core.natives.temporalCall(op, this.#value, other, undefined, record),
    );
  }

  with(fields: unknown, options?: unknown): PlainMonthDay {
    const self = PlainMonthDay.brand.receive(this, "with");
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
    record.overflow = Core.overflow(options, "Temporal.PlainYearMonth.prototype.with");
    return PlainMonthDay.made(self.#core, self.#call("with", undefined, record));
  }

  equals(other: unknown): unknown {
    const self = PlainMonthDay.brand.receive(this, "equals");
    const target = self.#core.monthDay(other, undefined, `${NAME}.prototype.equals`);
    return self.#core.natives.temporalCall("equals", self.#value, target, undefined, {});
  }

  toLocaleString(locales?: unknown, options?: unknown): unknown {
    const self = PlainMonthDay.brand.receive(this, "toLocaleString");
    return self.#core.localized(
      self,
      locales,
      options,
      "DateTimeFormat",
      "Temporal.PlainMonthDay.prototype.toLocaleString",
    );
  }

  toString(options?: unknown): unknown {
    const self = PlainMonthDay.brand.receive(this, "toString");
    const read = Options.object(options, `${NAME}.prototype.toString`);
    const calendarName = Core.calendarName(read);
    return self.#core.natives.temporalCall("toString", self.#value, undefined, undefined, {
      calendarName,
    });
  }

  toJSON(): unknown {
    const self = PlainMonthDay.brand.receive(this, "toJSON");
    return self.#core.natives.temporalCall("toString", self.#value, undefined, undefined, {});
  }

  valueOf(): never {
    throw new TypeError(
      `Do not use ${NAME}.prototype.valueOf; use ${NAME}.prototype.compare for comparison.`,
    );
  }

  toPlainDate(item: unknown): PlainDate {
    const self = PlainMonthDay.brand.receive(this, "toPlainDate");
    const object = Core.receiver(item);
    if (object === undefined) throw Core.type("year argument must be an object.");
    const calendar = self.#core.calendarId(self.#value);
    const record = self.#core.fields(calendar, object, { year: true }, "none");
    return PlainDate.made(self.#core, self.#call("toPlainDate", undefined, record));
  }
}
