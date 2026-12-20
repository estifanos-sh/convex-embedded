import { type Infer, v } from "convex/values";

import { versionValidator } from "../component/chunked/version";
import { record } from "../lib/record";
import type { Ranked } from "../../../../docs/spec/sync/peers.yaml";
import type { Versioned } from "../../../../docs/spec/runtime/schema.yaml";

/** {@link Versioned} */
export const EMBEDDED = "embedded";

/** {@link Ranked} */
export const unitValidator = () =>
  v.object({
    unit: v.string(),
    marks: v.bytes(),
    sources: v.bytes(),
    cells: v.array(v.object({ cell: v.string(), source: v.number() })),
    room: v.optional(v.string()),
    epoch: v.optional(v.bytes()),
  });
export type Unit = Infer<ReturnType<typeof unitValidator>>;

/** {@link Ranked} */
export const writtenValidator = () =>
  v.object({ table: v.string(), rowId: v.string(), unit: unitValidator() });
export type Written = Infer<ReturnType<typeof writtenValidator>>;

/** {@link Versioned} */
export const embeddedValidator = () =>
  v.object({
    versions: v.optional(v.record(v.string(), versionValidator())),
    units: v.optional(v.array(unitValidator())),
  });

/** {@link Versioned} */
export class Embedded {
  constructor(
    readonly versions: Record<string, unknown>,
    readonly units: readonly Unit[],
  ) {}

  static decode(this: void, row: unknown): Embedded {
    const held = record(record(row)?.[EMBEDDED]);
    const units = held?.["units"];
    return new Embedded(
      record(held?.["versions"]) ?? {},
      Array.isArray(units) ? units.flatMap((unit) => Embedded.#unit(unit) ?? []) : [],
    );
  }

  /** {@link Versioned} */
  get value(): Record<string, unknown> | undefined {
    const versions = Object.keys(this.versions).length === 0 ? {} : { versions: this.versions };
    const units = this.units.length === 0 ? {} : { units: [...this.units] };
    const value = { ...versions, ...units };
    return Object.keys(value).length === 0 ? undefined : value;
  }

  /** {@link Versioned} */
  get shown(): Record<string, unknown> | undefined {
    return Object.keys(this.versions).length === 0 ? undefined : this.versions;
  }

  with(versions: Record<string, unknown>): Embedded {
    return new Embedded(versions, this.units);
  }

  /** {@link Ranked} */
  placing(written: readonly Unit[]): Embedded {
    const named = new Map(this.units.map((unit) => [unit.unit, unit]));
    for (const unit of written) named.set(unit.unit, unit);
    return new Embedded(this.versions, [...named.values()]);
  }

  static #unit(this: void, value: unknown): Unit | undefined {
    const held = record(value);
    const unit = held?.["unit"];
    const marks = held?.["marks"];
    const sources = held?.["sources"];
    const cells = held?.["cells"];
    const room = held?.["room"];
    const epoch = held?.["epoch"];
    if (
      typeof unit !== "string" ||
      !(marks instanceof ArrayBuffer) ||
      !(sources instanceof ArrayBuffer) ||
      !Array.isArray(cells)
    )
      return undefined;
    return {
      unit,
      marks,
      sources,
      cells: cells.flatMap((each) => {
        const one = record(each);
        const cell = one?.["cell"];
        const source = one?.["source"];
        return typeof cell === "string" && typeof source === "number" ? [{ cell, source }] : [];
      }),
      ...(typeof room === "string" ? { room } : {}),
      ...(epoch instanceof ArrayBuffer ? { epoch } : {}),
    };
  }
}
