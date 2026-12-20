import { Brand } from "./brand";
import { Core } from "./core";
import { Made } from "./made";
import { PlainDate } from "./plain-date";
import type { Laid } from "../../../../../../docs/spec/runtime/shim.yaml";

const NAME = "Temporal.PlainMonthDay";

/** {@link Laid} */
export class PlainMonthDay {
  readonly #made: Made;

  static readonly brand = new Brand<PlainMonthDay>("PlainMonthDay", "PlainMonthDay", (value) =>
    typeof value === "object" && value !== null && #made in value
      ? { self: value, core: value.#made.core, value: value.#made.value }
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

  static made(core: Core, value: object): PlainMonthDay {
    return new PlainMonthDay(new Made(core, value));
  }

  static from(core: Core, item: unknown, options: unknown): PlainMonthDay {
    return PlainMonthDay.made(core, core.monthDay(item, options, `${NAME}.from`));
  }

  with(fields: unknown, options?: unknown): PlainMonthDay {
    const self = PlainMonthDay.brand.receive(this, "with");
    const value = self.#made.with(
      fields,
      options,
      { day: true, month: true, year: true },
      "Temporal.PlainYearMonth.prototype.with",
    );
    return PlainMonthDay.made(self.#made.core, value);
  }

  equals(other: unknown): unknown {
    const self = PlainMonthDay.brand.receive(this, "equals");
    const method = `${NAME}.prototype.equals`;
    return self.#made.ask("equals", self.#made.core.monthDay(other, undefined, method));
  }

  toLocaleString(locales?: unknown, options?: unknown): unknown {
    return PlainMonthDay.brand
      .receive(this, "toLocaleString")
      .#made.localized(this, locales, options, NAME);
  }

  toString(options?: unknown): unknown {
    const self = PlainMonthDay.brand.receive(this, "toString");
    return self.#made.named(options, `${NAME}.prototype.toString`);
  }

  toJSON(): unknown {
    return PlainMonthDay.brand.receive(this, "toJSON").#made.json();
  }

  valueOf(): never {
    throw Made.unordered(NAME);
  }

  toPlainDate(item: unknown): PlainDate {
    const self = PlainMonthDay.brand.receive(this, "toPlainDate");
    return PlainDate.made(self.#made.core, self.#made.plainDate(item, { year: true }));
  }
}
