import type { Value as ConvexValue } from "convex/values";

import { omitFields } from "../lib/hash";
import { Value } from "./value";
import type { Image } from "../storage/push";
import type { TableDef, WriteBatch } from "../storage/types";
import type { BaseVersion, ReadTracker } from "./query";

function wireAfterImage(table: TableDef | undefined, data: Record<string, unknown>): ConvexValue {
  const omitted = (table?.mergeFields ?? []).map(({ field }) => field);
  return Value.check(omitted.length === 0 ? data : omitFields(data, omitted));
}

/**
 * Each row the batch writes as the write left it: its plain fields, and apart from them the
 * collaborative values the mutation wrote, which a refused write's revision restores.
 */
export function afterImages(
  batch: WriteBatch,
  tables: ReadonlyMap<string, TableDef>,
  written: Iterable<{ table: string; id: string; field: string; value: unknown }> = [],
): Image[] {
  const key = (table: string, id: string) => `${table}\u0000${id}`;
  const collaborative = new Map<string, Record<string, ConvexValue>>();
  for (const { table, id, field, value } of written) {
    const fields = collaborative.get(key(table, id)) ?? {};
    fields[field] = Value.check(value);
    collaborative.set(key(table, id), fields);
  }
  const candidates = new Map<string, Image>();
  for (const docWrite of batch.docWrites) {
    const fields = collaborative.get(key(docWrite.table, docWrite.id));
    candidates.set(key(docWrite.table, docWrite.id), {
      content: "value",
      table: docWrite.table,
      rowId: docWrite.id,
      value: wireAfterImage(tables.get(docWrite.table), docWrite.data),
      ...(fields === undefined ? {} : { collaborative: fields }),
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

/**
 * The collaborative fields a pushed mutation read without writing them, one entry per row: the
 * replay waits until the deployment holds what each read saw.
 */
export class ReadSet implements ReadTracker {
  private readonly points = new Map<
    string,
    { table: string; id: string; merge: Map<string, BaseVersion["merge"][number]> }
  >();
  /** Each collaborative field the mutation writes, which no merge witness names. */
  private readonly unwitnessed = new Set<string>();

  table(): void {}

  range(): void {}

  point(base: BaseVersion): void {
    const key = `${base.table}\u0000${base.id}`;
    let held = this.points.get(key);
    if (held === undefined) {
      held = { table: base.table, id: base.id, merge: new Map() };
      this.points.set(key, held);
    }
    for (const witness of base.merge)
      if (!held.merge.has(witness.field)) held.merge.set(witness.field, witness);
  }

  written(table: string, id: string, field: string): void {
    this.unwitnessed.add(`${table}\u0000${id}\u0000${field}`);
  }

  /** Every row whose collaborative fields the mutation read, as the push envelope carries it. */
  witnesses(): Array<{ table: string; rowId: string; merge: BaseVersion["merge"] }> {
    return [...this.points.values()].flatMap(({ table, id, merge }) => {
      const read = [...merge.values()].filter(
        ({ field }) => !this.unwitnessed.has(`${table}\u0000${id}\u0000${field}`),
      );
      return read.length === 0 ? [] : [{ table, rowId: id, merge: read }];
    });
  }
}
