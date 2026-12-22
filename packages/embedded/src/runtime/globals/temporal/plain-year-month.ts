import { Brand } from "./brand";
import { Core } from "./core";
import { Made } from "./made";
import { PlainDate } from "./plain-date";
import type { Laid } from "../../../../../../docs/spec/runtime/shim.yaml";

const NAME = "Temporal.PlainYearMonth";

/** {@link Laid} */
export class PlainYearMonth {
  readonly #made: Made;

  static readonly brand = new Brand<PlainYearMonth>(
    "PlainYearMonth",
    "PlainYearMonth",
    (value) =>
      typeof value === "object" && value !== null && #made in value
        ? { self: value, made: value.#made }
        : undefined,
    (core, value) => new PlainYearMonth(new Made(core, value)),
  );

  constructor(
    context: Core | Made,
    isoYear?: unknown,
    isoMonth?: unknown,
    calendar?: unknown,
    referenceIsoDay?: unknown,
  ) {
    if (context instanceof Made) {
      this.#made = context;
      return;
    }
    const year = Core.truncation(isoYear);
    const month = Core.truncation(isoMonth);
    const id = context.canonical(calendar);
    const day = referenceIsoDay === undefined ? 1 : Core.truncation(referenceIsoDay);
    if (!PlainDate.iso(year, month, day)) throw Core.range("Invalid ISO date.");
    this.#made = new Made(
      context,
      context.natives.temporalMake("PlainYearMonth", {
        year,
        month,
        day,
        calendar: id,
      }),
    );
  }

  with(fields: unknown, options?: unknown): PlainYearMonth {
    const self = PlainYearMonth.brand.receive(this, "with");
    const value = self.#made.with(
      fields,
      options,
      { month: true, year: true },
      `${NAME}.prototype.with`,
    );
    return PlainYearMonth.brand.made(self.#made.core, value);
  }

  toPlainDate(item: unknown): PlainDate {
    const self = PlainYearMonth.brand.receive(this, "toPlainDate");
    return PlainDate.brand.made(self.#made.core, self.#made.plainDate(item, { day: true }));
  }
}
