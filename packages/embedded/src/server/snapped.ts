import type { GenericDataModel, GenericDocument, GenericMutationCtx } from "convex/server";
import type { GenericId } from "convex/values";

import { Rows } from "../lib/rows";
import { Settles } from "./settles";
import type { Snapshot } from "../../../../docs/spec/fields/log.yaml";
import type { Stale } from "../../../../docs/spec/runtime/meta.yaml";

type Named = { readonly table: string; readonly rowId: string };

/** {@link Snapshot} */
export class Snapped {
  readonly #rows = new Rows<GenericDocument | null>();

  constructor(
    private readonly ctx: Pick<GenericMutationCtx<GenericDataModel>, "db" | "meta" | "runQuery">,
    private readonly named: readonly Named[],
    private readonly behind = false,
  ) {}

  get(table: string, rowId: string): GenericDocument | null | undefined {
    return this.#rows.get(table, rowId);
  }

  /** {@link Snapshot} */
  learn(table: string, rowId: string, row: GenericDocument | null): void {
    if (!this.#rows.has(table, rowId)) this.#rows.set(table, rowId, row);
  }

  /** {@link Snapshot} */
  async stand(): Promise<void> {
    await this.read(this.named);
  }

  /** {@link Snapshot} */
  async row(table: string, rowId: string): Promise<GenericDocument | null> {
    if (!this.#rows.has(table, rowId)) await this.read([{ table, rowId }, ...this.named]);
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
    const { rows: read, at } = this.behind
      ? { rows: [], at: undefined }
      : await Settles.read(
          this.ctx,
          asked.map(({ table, id }) => ({ table, id })),
        );
    const own = at === meta.getSnapshotTs();
    for (const [n, { table, rowId, id }] of asked.entries())
      this.learn(table, rowId, own ? (read[n] ?? null) : await db.get(table, id));
  }

  /** docs/spec/fields/log.yaml, Inserted; docs/spec/mutations/nested.yaml, Seated */
  async written(rows: readonly Named[]): Promise<void> {
    const { db } = this.ctx;
    const named = new Rows<true>();
    for (const { table, rowId } of this.named) named.set(table, rowId, true);
    for (const { table, rowId } of rows) {
      if (named.has(table, rowId)) continue;
      const id = db.normalizeId(table, rowId);
      this.#rows.set(table, rowId, id === null ? null : await db.get(table, id));
    }
  }
}
