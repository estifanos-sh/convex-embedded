import { Brand } from "./brand";
import { Core } from "./core";
import { Made } from "./made";
import { PlainDate } from "./plain-date";
import type { Laid } from "../../../../../../docs/spec/runtime/shim.yaml";

/** {@link Laid} */
export class PlainMonthDay {
  readonly #made: Made;

  static readonly brand = new Brand<PlainMonthDay>(
    "PlainMonthDay",
    "PlainMonthDay",
    (value) =>
      typeof value === "object" && value !== null && #made in value
        ? { self: value, made: value.#made }
        : undefined,
    (core, value) => new PlainMonthDay(new Made(core, value)),
  );

  constructor(
    context: Core | Made,
    isoMonth?: unknown,
    isoDay?: unknown,
    calendar?: unknown,
    referenceIsoYear?: unknown,
  ) {
    if (context instanceof Made) {
      this.#made = context;
      return;
    }
    const month = Core.truncation(isoMonth);
    const day = Core.truncation(isoDay);
    const id = context.canonical(calendar);
    const year = referenceIsoYear === undefined ? 1972 : Core.truncation(referenceIsoYear);
    if (!PlainDate.iso(year, month, day)) throw Core.range("Invalid ISO date.");
    this.#made = new Made(
      context,
      context.natives.temporalMake("PlainMonthDay", { year, month, day, calendar: id }),
    );
  }

  with(fields: unknown, options?: unknown): PlainMonthDay {
    const self = PlainMonthDay.brand.receive(this, "with");
    const value = self.#made.with(
      fields,
      options,
      { day: true, month: true, year: true },
      "Temporal.PlainYearMonth.prototype.with",
    );
    return PlainMonthDay.brand.made(self.#made.core, value);
  }

  toPlainDate(item: unknown): PlainDate {
    const self = PlainMonthDay.brand.receive(this, "toPlainDate");
    return PlainDate.brand.made(self.#made.core, self.#made.plainDate(item, { year: true }));
  }
}
