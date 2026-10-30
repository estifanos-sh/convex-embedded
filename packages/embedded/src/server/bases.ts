import type { Based, Read, Rows } from "../component/sequenced/answers";
import { Heads, type Row, type Source } from "./heads";
import type { Installation } from "./installation";
import type { Absent } from "../../../../docs/spec/fields/disclosure.yaml";
import type { Reads } from "../../../../docs/spec/fields/merge.yaml";

/** One field's `B` as a mutation read it: its `fieldRef`, and the base it compiles against. */
export interface Base {
  readonly ref: string;
  readonly base: Based;
}

/** A row's lineage and the `B` of each of its fields read so far. */
interface Held {
  readonly table: string;
  readonly rowId: string;
  readonly lineage: string;
  readonly fields: Map<string, Base>;
}

/**
 * A mutation's reads of collaborative fields ({@link Reads}): each field's `B`, read
 * once and kept for the write that compiles against it, from what a batch's prepare read ahead (the
 * fields the device's run read, at the seqs it read them) or from the component when the run first
 * reads a field. A read of a row builds every field of it; a field written but never read (a blind
 * patch) is read alone when its write compiles, so a write with no read stands on the same `B` as a
 * read-then-write and reads no other field of its row.
 */
export class Bases implements Source {
  readonly #held = new Map<string, Held>();

  constructor(
    private readonly installation: Installation,
    /** The component read of `rows`' `B`: a replay's, or a hosted mutation's. */
    private readonly fetch: (rows: Rows) => Promise<Read>,
    ahead: Read = [],
  ) {
    for (const row of ahead) this.#take(row);
  }

  static #key(this: void, table: string, rowId: string): string {
    return `${table}\u0000${rowId}`;
  }

  #take(row: Read[number]): void {
    const key = Bases.#key(row.table, row.rowId);
    const held = this.#held.get(key) ?? {
      table: row.table,
      rowId: row.rowId,
      lineage: row.lineage,
      fields: new Map(),
    };
    this.#held.set(key, held);
    for (const { field, ref, base } of row.fields) held.fields.set(field, { ref, base });
  }

  /** Every `B` read so far, as a read-ahead hands it on: what a nested call of the run starts from. */
  get ahead(): Read {
    return [...this.#held.values()].map(({ table, rowId, lineage, fields }) => ({
      table,
      rowId,
      lineage,
      fields: [...fields].map(([field, { ref, base }]) => ({ field, ref, base })),
    }));
  }

  /** Read the fields `wanted` names of each row of `table` that no read has held yet. */
  async #fields(table: string, wanted: ReadonlyMap<string, readonly string[]>): Promise<void> {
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
    for (const batch of Heads.batches(rows, kinds?.size ?? 1))
      for (const row of await this.fetch(batch)) this.#take(row);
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
      out.set(rowId, {
        lineage: row.lineage,
        fields: declared.flatMap((field) => {
          const held = row.fields.get(field);
          return held === undefined ||
            (held.base.token === "" && definitions?.get(field)?.optional === true)
            ? []
            : [{ field, ref: held.ref, value: Heads.value(held.base) }];
        }),
      });
    }
    return out;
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
