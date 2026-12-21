import { type Infer, v } from "convex/values";

import { versionValidator } from "../component/chunked/version";
import { record } from "../lib/record";
import type { Ranked } from "../../../../docs/spec/sync/peers.yaml";
import type { Versioned } from "../../../../docs/spec/runtime/schema.yaml";
import type { Inline } from "../../../../docs/spec/fields/lineage.yaml";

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

/** {@link Inline} */
export const inlineFields = () => ({
  lineage: v.optional(v.string()),
  refs: v.optional(v.record(v.string(), v.string())),
});

/** {@link Versioned} */
export const embeddedValidator = () =>
  v.object({
    versions: v.optional(v.record(v.string(), versionValidator())),
    units: v.optional(v.array(unitValidator())),
    ...inlineFields(),
  });

/** {@link Versioned} */
export class Embedded {
  constructor(
    readonly versions: Record<string, unknown>,
    /** {@link Ranked} */
    readonly held: readonly unknown[],
    /** {@link Inline} */
    readonly lineage: string | undefined,
    /** {@link Inline} */
    readonly refs: Readonly<Record<string, string>>,
  ) {}

  static decode(this: void, row: unknown): Embedded {
    const held = record(record(row)?.[EMBEDDED]);
    const units = held?.["units"];
    const lineage = held?.["lineage"];
    const refs: Record<string, string> = {};
    for (const [path, named] of Object.entries(record(held?.["refs"]) ?? {}))
      if (typeof named === "string") refs[path] = named;
    return new Embedded(
      record(held?.["versions"]) ?? {},
      Array.isArray(units) ? units : [],
      typeof lineage === "string" ? lineage : undefined,
      refs,
    );
  }

  /** {@link Ranked} */
  get units(): Unit[] {
    return this.held.flatMap((unit) => Embedded.#unit(unit) ?? []);
  }

  /** {@link Versioned} */
  get value(): Record<string, unknown> | undefined {
    const versions = Object.keys(this.versions).length === 0 ? {} : { versions: this.versions };
    const held = this.units;
    const units = held.length === 0 ? {} : { units: held };
    const value = { ...versions, ...units, ...Embedded.inline(this) };
    return Object.keys(value).length === 0 ? undefined : value;
  }

  /** {@link Versioned} */
  get shown(): Record<string, unknown> | undefined {
    return Object.keys(this.versions).length === 0 ? undefined : this.versions;
  }

  with(versions: Record<string, unknown>): Embedded {
    return new Embedded(versions, this.held, this.lineage, this.refs);
  }

  /** {@link Inline} */
  static inline(
    this: void,
    row: {
      readonly lineage?: string | undefined;
      readonly refs?: Readonly<Record<string, string>> | undefined;
    },
  ): { lineage?: string; refs?: Record<string, string> } {
    const { lineage, refs = {} } = row;
    return {
      ...(lineage === undefined ? {} : { lineage }),
      ...(Object.keys(refs).length === 0 ? {} : { refs: { ...refs } }),
    };
  }

  /** {@link Inline} */
  filed(lineage: string | undefined, refs: Readonly<Record<string, string>>): Embedded {
    return new Embedded(this.versions, this.held, lineage, refs);
  }

  /** {@link Ranked} */
  placing(written: readonly Unit[]): Embedded {
    const named = new Map(this.units.map((unit) => [unit.unit, unit]));
    for (const unit of written) named.set(unit.unit, unit);
    return new Embedded(this.versions, [...named.values()], this.lineage, this.refs);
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
