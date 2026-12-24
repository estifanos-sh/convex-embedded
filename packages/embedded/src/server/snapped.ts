import type { GenericDataModel, GenericDocument, GenericMutationCtx } from "convex/server";
import type { GenericId } from "convex/values";

import { Rows } from "../lib/rows";
import { Settles } from "./settles";
import type { Overlay } from "./overlay";
import type { Snapshot } from "../../../../docs/spec/fields/log.yaml";
import type { Stale } from "../../../../docs/spec/runtime/meta.yaml";

type Named = { readonly table: string; readonly rowId: string };

/** {@link Snapshot} */
export class Snapped {
  readonly #rows = new Rows<GenericDocument | null>();

  /** docs/spec/sync/push.yaml, Refused */
  #stale: boolean;

  constructor(
    private readonly ctx: Pick<GenericMutationCtx<GenericDataModel>, "db" | "meta" | "runQuery">,
    private readonly named: readonly Named[],
    private readonly standing: Overlay,
    behind = false,
  ) {
    this.#stale = !behind;
  }

  get(table: string, rowId: string): GenericDocument | null | undefined {
    return this.#rows.get(table, rowId);
  }

  /** {@link Snapshot} */
  learn(table: string, rowId: string, row: GenericDocument | null): void {
    if (!this.#rows.has(table, rowId)) this.#rows.set(table, rowId, row);
  }

  /** {@link Snapshot} */
  async stand(own: readonly Named[] = this.named): Promise<void> {
    await this.read(this.began ? this.named : own);
  }

  /** {@link Snapshot} */
  async row(table: string, rowId: string): Promise<GenericDocument | null> {
    if (!this.#rows.has(table, rowId))
      await this.read([{ table, rowId }, ...(this.began ? this.named : [])]);
    return this.#rows.get(table, rowId) ?? null;
  }

  /** {@link Snapshot}, {@link Stale} */
  async read(rows: readonly Named[]): Promise<void> {
    const { db, meta } = this.ctx;
    const asked: (Named & { readonly id: GenericId<string> })[] = [];
    for (const { table, rowId } of Rows.distinct(rows)) {
      if (this.#rows.has(table, rowId)) continue;
      const id = db.normalizeId(table, rowId);
      if (id === null) this.#rows.set(table, rowId, null);
      else asked.push({ table, rowId, id });
    }
    if (asked.length === 0) return;
    const { rows: read, at } = this.began
      ? await Settles.read(
          this.ctx,
          asked.map(({ table, id }) => ({ table, id })),
        )
      : { rows: [], at: undefined };
    const own = at === meta.getSnapshotTs();
    for (const [n, { table, rowId, id }] of asked.entries())
      this.learn(
        table,
        rowId,
        this.#over(table, rowId, own ? (read[n] ?? null) : await db.get(table, id)),
      );
  }

  /** docs/spec/sync/push.yaml, Refused */
  behind(patched: Iterable<readonly [string, string, unknown]>, wrote: boolean): void {
    if (wrote) {
      this.#rows.clear();
      this.#stale = false;
      return;
    }
    for (const [table, rowId] of patched) {
      const row = this.#rows.get(table, rowId);
      if (row !== undefined) this.#rows.set(table, rowId, this.#over(table, rowId, row));
    }
  }

  get began(): boolean {
    return this.#stale && this.standing.written === 0;
  }

  #over(table: string, rowId: string, row: GenericDocument | null): GenericDocument | null {
    return row === null ? null : this.standing.over(table, rowId, row);
  }

  /** docs/spec/fields/log.yaml, Inserted; docs/spec/mutations/nested.yaml, Seated */
  async written(rows: readonly Named[]): Promise<void> {
    const { db } = this.ctx;
    const named = new Rows<true>();
    for (const { table, rowId } of this.named) named.set(table, rowId, true);
    for (const { table, rowId } of rows) {
      if (named.has(table, rowId) && this.#rows.has(table, rowId)) continue;
      const id = db.normalizeId(table, rowId);
      this.#rows.set(table, rowId, id === null ? null : await db.get(table, id));
    }
  }
}
