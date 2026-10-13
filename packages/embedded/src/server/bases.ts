import type { Based } from "../component/sequenced/answers";
import type { Read, Rows } from "../component/sequenced/reads";
import { Heads, type Row, type Source } from "./heads";
import type { Installation } from "./installation";

/** One field's `B` as a mutation read it: its `fieldRef`, and the base it compiles against. */
export interface Base {
  readonly ref: string;
  readonly base: Based;
}

/**
 * A mutation's reads of collaborative fields (protocol §4.2): each field's `B`, read once, from
 * the rows a batch's prepare read ahead or from the component on the first read of a row, and
 * kept for the write that compiles against it. A field written but never read (a blind patch) is
 * read when its write compiles, so a write with no read stands on the same `B` as a read-then-write.
 */
export class Bases implements Source {
  readonly #held = new Map<string, Read[number]>();

  constructor(
    private readonly installation: Installation,
    /** The component read of `rows`' `B`: a replay's, or a hosted mutation's. */
    private readonly fetch: (rows: Rows) => Promise<Read>,
    ahead: Read = [],
  ) {
    for (const row of ahead) this.#held.set(Bases.#key(row.table, row.rowId), row);
  }

  static #key(this: void, table: string, rowId: string): string {
    return `${table}\u0000${rowId}`;
  }

  async #rows(table: string, rowIds: readonly string[]): Promise<void> {
    const missing = rowIds.filter((rowId) => !this.#held.has(Bases.#key(table, rowId)));
    if (missing.length === 0) return;
    const rows = Heads.rows(this.installation, table, missing);
    for (const batch of Heads.batches(rows, this.installation.kinds.get(table)?.size ?? 1))
      for (const row of await this.fetch(batch))
        this.#held.set(Bases.#key(row.table, row.rowId), row);
  }

  async read(table: string, rowIds: readonly string[]): Promise<ReadonlyMap<string, Row>> {
    await this.#rows(table, rowIds);
    const kinds = this.installation.kinds.get(table);
    const out = new Map<string, Row>();
    for (const rowId of rowIds) {
      const row = this.#held.get(Bases.#key(table, rowId));
      if (row === undefined) continue;
      out.set(rowId, {
        lineage: row.lineage,
        fields: row.fields.map(({ field, ref, base }) => ({
          field,
          ref,
          value: Heads.value(base, kinds?.get(field)),
        })),
      });
    }
    return out;
  }

  /** The `B` of one field of a row, read now when no read of the row came first. */
  async based(table: string, rowId: string, field: string): Promise<Base | undefined> {
    await this.#rows(table, [rowId]);
    const held = this.#held
      .get(Bases.#key(table, rowId))
      ?.fields.find((each) => each.field === field);
    return held === undefined ? undefined : { ref: held.ref, base: held.base };
  }

  /** A row's lineage id, once a read of it came. */
  lineage(table: string, rowId: string): string | undefined {
    return this.#held.get(Bases.#key(table, rowId))?.lineage;
  }
}
