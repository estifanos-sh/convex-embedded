import { Value } from "./value";
import type { Image } from "../storage/push";
import type { WriteBatch } from "../storage/types";
import type { BaseVersion, ReadTracker } from "./query";

/**
 * Each row the batch writes as the write left it: its plain fields, which are all a staged row
 * holds. The store names the collaborative fields its record writes in the commit that authors it.
 */
export function afterImages(batch: WriteBatch): Image[] {
  const key = (table: string, id: string) => `${table}\u0000${id}`;
  const candidates = new Map<string, Image>();
  for (const docWrite of batch.docWrites) {
    candidates.set(key(docWrite.table, docWrite.id), {
      content: "value",
      table: docWrite.table,
      rowId: docWrite.id,
      value: Value.check(docWrite.data),
      collaborative: [],
      creationTime: docWrite.creationTime,
    });
  }
  for (const deleted of batch.deletes) {
    candidates.set(key(deleted.table, deleted.id), {
      content: "deleted",
      table: deleted.table,
      rowId: deleted.id,
    });
  }
  return Array.from(candidates.values());
}

/** The rows whose collaborative fields a pushed mutation read, one entry per row. */
export class ReadSet implements ReadTracker {
  private readonly points = new Map<string, BaseVersion>();

  table(): void {}

  range(): void {}

  point(base: BaseVersion): void {
    this.points.set(`${base.table}\u0000${base.id}`, base);
  }

  /** Every row whose collaborative fields the mutation read, as the push envelope carries it. */
  rows(): Array<{ table: string; rowId: string }> {
    return [...this.points.values()].map(({ table, id }) => ({ table, rowId: id }));
  }
}
