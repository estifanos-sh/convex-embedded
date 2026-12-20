import { Brand } from "./brand";
import { Core } from "./core";
import { Made } from "./made";
import { Duration } from "./duration";
import { PlainDate } from "./plain-date";
import type { Laid } from "../../../../../../docs/spec/runtime/shim.yaml";

const NAME = "Temporal.PlainYearMonth";

/** {@link Laid} */
export class PlainYearMonth {
  readonly #made: Made;

  static readonly brand = new Brand<PlainYearMonth>("PlainYearMonth", "PlainYearMonth", (value) =>
    typeof value === "object" && value !== null && #made in value
      ? { self: value, core: value.#made.core, value: value.#made.value }
      : undefined,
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

  static made(core: Core, value: object): PlainYearMonth {
    return new PlainYearMonth(new Made(core, value));
  }

  static from(core: Core, item: unknown, options: unknown): PlainYearMonth {
    return PlainYearMonth.made(core, core.yearMonth(item, options, `${NAME}.from`));
  }

  static compare(core: Core, one: unknown, two: unknown): unknown {
    const method = `${NAME}.compare`;
    const left = core.yearMonth(one, undefined, method);
    const right = core.yearMonth(two, undefined, method);
    return core.natives.temporalCall("compare", left, right, undefined, {});
  }

  with(fields: unknown, options?: unknown): PlainYearMonth {
    const self = PlainYearMonth.brand.receive(this, "with");
    const value = self.#made.with(
      fields,
      options,
      { month: true, year: true },
      `${NAME}.prototype.with`,
    );
    return PlainYearMonth.made(self.#made.core, value);
  }

  add(duration: unknown, options?: unknown): PlainYearMonth {
    return PlainYearMonth.brand.receive(this, "add").#add("add", duration, options);
  }

  subtract(duration: unknown, options?: unknown): PlainYearMonth {
    return PlainYearMonth.brand.receive(this, "subtract").#add("subtract", duration, options);
  }

  #add(op: string, duration: unknown, options: unknown): PlainYearMonth {
    const method = `${NAME}.prototype.${op}`;
    return PlainYearMonth.made(this.#made.core, this.#made.added(op, duration, options, method));
  }

  until(other: unknown, options?: unknown): Duration {
    return PlainYearMonth.brand.receive(this, "until").#difference("until", other, options);
  }

  since(other: unknown, options?: unknown): Duration {
    return PlainYearMonth.brand.receive(this, "since").#difference("since", other, options);
  }

  #difference(op: string, other: unknown, options: unknown): Duration {
    const method = `${NAME}.prototype.${op}`;
    const target = this.#made.core.yearMonth(other, undefined, method);
    return Duration.made(
      this.#made.core,
      this.#made.calendarDifference(op, target, options, method),
    );
  }

  equals(other: unknown): unknown {
    const self = PlainYearMonth.brand.receive(this, "equals");
    const method = `${NAME}.prototype.equals`;
    return self.#made.ask("equals", self.#made.core.yearMonth(other, undefined, method));
  }

  toLocaleString(locales?: unknown, options?: unknown): unknown {
    return PlainYearMonth.brand
      .receive(this, "toLocaleString")
      .#made.localized(this, locales, options, NAME);
  }

  toString(options?: unknown): unknown {
    const self = PlainYearMonth.brand.receive(this, "toString");
    return self.#made.named(options, `${NAME}.prototype.toString`);
  }

  toJSON(): unknown {
    return PlainYearMonth.brand.receive(this, "toJSON").#made.json();
  }

  valueOf(): never {
    throw Made.unordered(NAME);
  }

  toPlainDate(item: unknown): PlainDate {
    const self = PlainYearMonth.brand.receive(this, "toPlainDate");
    return PlainDate.made(self.#made.core, self.#made.plainDate(item, { day: true }));
  }
}
