import { type Infer, v, type Value as ConvexValue } from "convex/values";

import { type Version, versionValidator } from "../component/chunked/version";
import { Reader } from "../lib/reader";
import { record } from "../lib/record";
import { decodeValue } from "../runtime/context/values";
import { Writer } from "../lib/writer";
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
    epoch: v.optional(v.bytes()),
  });
export type Unit = Infer<ReturnType<typeof unitValidator>>;

/** {@link Ranked} */
export const writtenValidator = () =>
  v.object({
    table: v.string(),
    rowId: v.string(),
    unit: unitValidator(),
    room: v.optional(v.bytes()),
  });
export type Written = Infer<ReturnType<typeof writtenValidator>>;
/** {@link Ranked} */
export type Placement = Pick<Written, "unit" | "room">;

/** {@link Ranked} */
export const heldFields = () => ({
  units: v.optional(v.array(unitValidator())),
  placed: v.optional(v.bytes()),
});

/** {@link Inline} */
export const inlineFields = () => ({
  lineage: v.optional(v.string()),
  refs: v.optional(v.record(v.string(), v.string())),
});

/** {@link Versioned} */
export const embeddedValidator = () =>
  v.object({
    versions: v.optional(v.record(v.string(), versionValidator())),
    units: v.optional(v.bytes()),
    room: v.optional(v.bytes()),
    lineage: v.optional(v.string()),
    pairs: v.optional(v.record(v.string(), v.string())),
  });

const REFERENCE = 60;
const ROOM = 32;

/** {@link Versioned} */
export class Embedded {
  #units: Unit[] | undefined;

  constructor(
    readonly versions: Record<string, unknown>,
    /** {@link Ranked} */
    readonly held: ArrayBuffer | undefined,
    /** {@link Ranked} */
    readonly room: ArrayBuffer | undefined,
    /** {@link Inline} */
    readonly lineage: string | undefined,
    /** {@link Inline} */
    readonly pairs: Readonly<Record<string, string>>,
  ) {}

  static decode(this: void, row: unknown): Embedded {
    const held = record(record(row)?.[EMBEDDED]);
    const units = held?.["units"];
    const room = held?.["room"];
    const lineage = held?.["lineage"];
    const pairs: Record<string, string> = {};
    for (const [id, named] of Object.entries(record(held?.["pairs"]) ?? {}))
      if (typeof named === "string") pairs[id] = named;
    return new Embedded(
      record(held?.["versions"]) ?? {},
      units instanceof ArrayBuffer ? units : undefined,
      room instanceof ArrayBuffer && room.byteLength === ROOM ? room : undefined,
      typeof lineage === "string" ? lineage : undefined,
      pairs,
    );
  }

  version(name: string): Version | undefined {
    const entry: unknown = this.versions[name];
    if (typeof entry !== "object" || entry === null) return undefined;
    const counter: unknown = Reflect.get(entry, "counter");
    const nonce: unknown = Reflect.get(entry, "nonce");
    return typeof counter === "number" && typeof nonce === "string"
      ? { counter, nonce }
      : undefined;
  }

  /** {@link Ranked} */
  get units(): Unit[] {
    this.#units ??= this.held === undefined ? [] : Embedded.#decoded(this.held, true).units;
    return this.#units;
  }

  /** {@link Ranked} */
  get sourced(): ReadonlySet<string> {
    return Embedded.cells(this.named);
  }

  /** {@link Ranked} */
  get named(): Uint8Array {
    return this.held === undefined ? new Uint8Array(0) : Embedded.#decoded(this.held, false).named;
  }

  /** {@link Ranked} */
  static cells(this: void, named: Uint8Array): ReadonlySet<string> {
    const cells = new Set<string>();
    if (named.length === 0) return cells;
    const input = new Reader(named);
    for (let left = input.count(); left > 0; left -= 1) {
      cells.add(input.name());
      input.u32();
    }
    return cells;
  }

  /** {@link Versioned} */
  get value(): Record<string, ConvexValue> | undefined {
    const value: Record<string, ConvexValue> = {};
    if (Object.keys(this.versions).length > 0) value["versions"] = decodeValue(this.versions) ?? {};
    if (this.held !== undefined) value["units"] = this.held;
    if (this.room !== undefined) value["room"] = this.room;
    if (this.lineage !== undefined) value["lineage"] = this.lineage;
    if (Object.keys(this.pairs).length > 0) value["pairs"] = { ...this.pairs };
    return Object.keys(value).length === 0 ? undefined : value;
  }

  /** {@link Versioned} */
  get shown(): Record<string, unknown> | undefined {
    return Object.keys(this.versions).length === 0 ? undefined : this.versions;
  }

  with(versions: Record<string, unknown>): Embedded {
    return new Embedded(versions, this.held, this.room, this.lineage, this.pairs);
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
  paired(id: string): string | undefined {
    return Object.hasOwn(this.pairs, id) ? this.pairs[id] : undefined;
  }

  /** {@link Inline} */
  filed(lineage: string | undefined, pairs: Readonly<Record<string, string>>): Embedded {
    return new Embedded(this.versions, this.held, this.room, lineage, pairs);
  }

  /** {@link Ranked} */
  placing(written: readonly Placement[], held: readonly Unit[] = this.units): Embedded {
    const named = new Map(held.map((unit) => [unit.unit, unit]));
    for (const { unit } of written) named.set(unit.unit, unit);
    const units = [...named.values()];
    return this.housed(
      units.length === 0 ? undefined : Embedded.encode(units),
      written.find(({ room }) => room !== undefined)?.room ?? this.room,
    );
  }

  /** {@link Ranked} */
  housed(units: ArrayBuffer | undefined, room: ArrayBuffer | undefined): Embedded {
    return new Embedded(this.versions, units, room, this.lineage, this.pairs);
  }

  /** {@link Ranked} */
  static encode(this: void, units: readonly Unit[]): ArrayBuffer {
    return Writer.encode((out) => {
      out.count(units.length);
      for (const { unit, marks, sources, cells, epoch } of units) {
        out.str(unit);
        out.bytes(new Uint8Array(marks));
        out.bytes(new Uint8Array(sources));
        out.count(cells.length);
        for (const { cell, source } of cells) {
          out.str(cell);
          out.count(source);
        }
        out.bool(epoch !== undefined);
        if (epoch !== undefined) out.raw(new Uint8Array(epoch));
      }
    }).slice().buffer;
  }

  /** {@link Ranked} */
  static #decoded(
    this: void,
    bytes: ArrayBuffer,
    whole: boolean,
  ): { units: Unit[]; named: Uint8Array } {
    const all = new Uint8Array(bytes);
    const input = new Reader(all);
    const units: Unit[] = [];
    let named = new Uint8Array(0);
    const read = new Set<string>();
    for (let left = input.count(); left > 0; left -= 1) {
      const unit = input.name();
      if (read.has(unit)) input.refuse("a unit name not read before");
      read.add(unit);
      const marks = input.bytes();
      const sources = input.bytes();
      const kept = new Reader(sources).count();
      const from = input.offset;
      const cells: Unit["cells"] = [];
      for (let count = input.count(); count > 0; count -= 1) {
        const cell = whole ? input.name() : undefined;
        if (cell === undefined) input.bytes();
        const source = input.u32();
        if (source >= kept) input.refuse("a source the unit keeps");
        if (cell !== undefined) cells.push({ cell, source });
      }
      if (unit === "") named = all.subarray(from, input.offset);
      const epoch = input.bool() ? input.take(REFERENCE).slice().buffer : undefined;
      if (whole)
        units.push({
          unit,
          marks: marks.slice().buffer,
          sources: sources.slice().buffer,
          cells,
          ...(epoch === undefined ? {} : { epoch }),
        });
    }
    input.finish();
    return { units, named };
  }
}
