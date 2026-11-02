import { jsonToConvex, type Value } from "convex/values";

import { Value as Values } from "../client/value";
import { DocumentSize } from "../lib/size";
import { Fits } from "../sequence/fits";
import type { Kind } from "../sequence/schema";

import type { Based, Read, Rows } from "../component/sequenced/answers";
import { Heads, type Row, type Source } from "./heads";
import type { Installation } from "./installation";
import type { Absent } from "../../../../docs/spec/fields/disclosure.yaml";
import type { Reads } from "../../../../docs/spec/fields/merge.yaml";
import type { Join } from "../../../../docs/spec/mutations/nested.yaml";
import type { Shared } from "../../../../docs/spec/fields/lineage.yaml";
import type { Fits as FitsLaw } from "../../../../docs/spec/runtime/limits/fields.yaml";

/** One field's `B` as a mutation read it: its `fieldRef`, and the base it compiles against. */
export interface Base {
  readonly ref: string;
  readonly base: Based;
}

/** A row's lineage, the `B` of each of its fields read so far, and those its run's join holds. */
interface Held {
  readonly table: string;
  readonly rowId: string;
  readonly lineage: string;
  readonly fields: Map<string, Base>;
  readonly handed: Set<string>;
}

/** Rows' fields by name, as a join is asked for the `B` it holds of them. */
export type Wanted = { table: string; rowId: string; fields: string[] }[];

/**
 * A mutation's reads of collaborative fields ({@link Reads}): each field's `B`, read
 * once and kept for the write that compiles against it, from what a batch's prepare read ahead (the
 * fields the device's run read, at the seqs it read them) or from the component when the run first
 * reads a field. A read of a row builds every field of it; a field written but never read (a blind
 * patch) is read alone when its write compiles, so a write with no read stands on the same `B` as a
 * read-then-write and reads no other field of its row. Once the run has a join, a field is read
 * from it before the component, and each `B` read from the component is handed to it ({@link Join}).
 */
export class Bases implements Source {
  readonly #held = new Map<string, Held>();
  readonly #parsed = new Map<string, Value>();
  readonly #hosted = new Map<string, Value>();

  constructor(
    private readonly installation: Installation,
    /** The component read of `rows`' `B`: a replay's, or a hosted mutation's. */
    private readonly fetch: (rows: Rows) => Promise<Read>,
    private readonly hosting: (table: string, field: string, value: Value) => Promise<Value>,
    ahead: Read = [],
    /** The `B` the run's join holds of `wanted`, none while it has no join. */
    private readonly joined: (wanted: Wanted) => Promise<Read> = async () => [],
  ) {
    for (const row of ahead) this.#take(row, false);
  }

  static #key(this: void, table: string, rowId: string): string {
    return `${table}\u0000${rowId}`;
  }

  #take(row: Read[number], handed: boolean): void {
    const key = Bases.#key(row.table, row.rowId);
    const held = this.#held.get(key) ?? {
      table: row.table,
      rowId: row.rowId,
      lineage: row.lineage,
      fields: new Map(),
      handed: new Set(),
    };
    this.#held.set(key, held);
    for (const { field, ref, base } of row.fields) {
      held.fields.set(field, { ref, base });
      if (handed) held.handed.add(field);
    }
  }

  /**
   * Each `B` read that the run's join does not hold, which the join holds from here on: only what
   * a read renders of it when the run `compiles` its record ({@link Join}).
   */
  hand(compiles: boolean): Read {
    const out: Read = [];
    for (const held of this.#held.values()) {
      const fields = [...held.fields].filter(([field]) => !held.handed.has(field));
      if (fields.length === 0) continue;
      for (const [field] of fields) held.handed.add(field);
      out.push({
        table: held.table,
        rowId: held.rowId,
        lineage: held.lineage,
        fields: fields.map(([field, { ref, base }]) => ({
          field,
          ref,
          base: compiles && base.token !== "" ? Bases.#shown(base) : base,
        })),
      });
    }
    return out;
  }

  static #shown(this: void, based: Based): Based {
    const { base, needs, token, text, marks, value, json } = based;
    return {
      base,
      needs,
      token,
      ...(text === undefined ? {} : { text }),
      ...(marks === undefined ? {} : { marks }),
      ...(value === undefined ? {} : { value }),
      ...(json === undefined ? {} : { json }),
    };
  }

  #missing(table: string, wanted: ReadonlyMap<string, readonly string[]>): Rows {
    const kinds = this.installation.kinds.get(table);
    const rows: Rows = [];
    for (const [rowId, fields] of wanted) {
      const held = this.#held.get(Bases.#key(table, rowId));
      const missing = fields.filter((field) => held?.fields.has(field) !== true);
      if (missing.length > 0)
        rows.push({
          table,
          rowId,
          fields: missing.map((field) => ({ field, kind: kinds?.get(field) })),
        });
    }
    return rows;
  }

  /** Read the fields `wanted` names of each row of `table` that no read has held yet. */
  async #fields(table: string, wanted: ReadonlyMap<string, readonly string[]>): Promise<void> {
    const width = this.installation.kinds.get(table)?.size ?? 1;
    for (const batch of Heads.batches(this.#missing(table, wanted), width)) {
      const asked = batch.map(({ table: of, rowId, fields }) => ({
        table: of,
        rowId,
        fields: fields.map(({ field }) => field),
      }));
      for (const row of await this.joined(asked)) this.#take(row, true);
      const rest = this.#missing(table, new Map(asked.map(({ rowId, fields }) => [rowId, fields])));
      if (rest.length > 0) for (const row of await this.fetch(rest)) this.#take(row, false);
    }
  }

  /**
   * Each of `rowIds`' lineage and fields as a mutation reads them, an optional field no write has
   * started left out ({@link Absent}).
   */
  async read(table: string, rowIds: readonly string[]): Promise<ReadonlyMap<string, Row>> {
    const kinds = this.installation.kinds.get(table);
    const definitions = this.installation.mergeFields.get(table);
    const declared = [...(kinds?.keys() ?? [])];
    await this.#fields(table, new Map(rowIds.map((rowId) => [rowId, declared])));
    const out = new Map<string, Row>();
    for (const rowId of rowIds) {
      const row = this.#held.get(Bases.#key(table, rowId));
      if (row === undefined) continue;
      const fields: Row["fields"][number][] = [];
      for (const field of declared) {
        const held = row.fields.get(field);
        if (
          held === undefined ||
          (held.base.token === "" && definitions?.get(field)?.optional === true)
        )
          continue;
        fields.push({
          field,
          ref: held.ref,
          value:
            held.base.json === undefined
              ? Values.clone(await this.hosted(table, field, held))
              : jsonToConvex(JSON.parse(held.base.json)),
          hosted: true,
        });
      }
      out.set(rowId, { lineage: row.lineage, fields });
    }
    return out;
  }

  /** `B` as the run's handler reads it, its ids hosted, read once a field ({@link Shared}). */
  async hosted(table: string, field: string, based: Base): Promise<Value> {
    if (based.base.json !== undefined) return this.rendered(based);
    let hosted = this.#hosted.get(based.ref);
    if (hosted === undefined) {
      hosted = await this.hosting(table, field, Heads.value(based.base));
      this.#hosted.set(based.ref, hosted);
    }
    return hosted;
  }

  /** {@link FitsLaw} */
  async bytes(table: string, field: string, based: Base, kind: Kind): Promise<number> {
    const { json } = based.base;
    return json === undefined
      ? Fits.size(kind, await this.hosted(table, field, based))
      : new DocumentSize().utf8(json);
  }

  /** {@link Shared} */
  rendered({ ref, base }: Base): Value {
    if (base.json === undefined) return Heads.value(base);
    let parsed = this.#parsed.get(ref);
    if (parsed === undefined) {
      parsed = jsonToConvex(JSON.parse(base.json));
      this.#parsed.set(ref, parsed);
    }
    return parsed;
  }

  /** The `B` of one field of a row, read now when no read of it came first. */
  async based(table: string, rowId: string, field: string): Promise<Base | undefined> {
    await this.#fields(table, new Map([[rowId, [field]]]));
    return this.#held.get(Bases.#key(table, rowId))?.fields.get(field);
  }

  /** The `B` of one field of a row, when a read already holds it; never read for this. */
  held(table: string, rowId: string, field: string): Base | undefined {
    return this.#held.get(Bases.#key(table, rowId))?.fields.get(field);
  }

  /** A row's lineage id, once a read of it came. */
  lineage(table: string, rowId: string): string | undefined {
    return this.#held.get(Bases.#key(table, rowId))?.lineage;
  }
}
