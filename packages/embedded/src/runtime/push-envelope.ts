import { Value } from "./value";
import { omitFields } from "../lib/hash";
import type { TableDef, WriteBatch } from "../storage/types";
import type { BaseVersion, ReadTracker } from "./query";

function wireAfterImage(table: TableDef | undefined, data: Record<string, unknown>): unknown {
  const omitted = (table?.mergeFields ?? []).map(({ field }) => field);
  return Value.json(omitted.length === 0 ? data : omitFields(data, omitted));
}

type AfterImage =
  | {
      content: "value";
      table: string;
      rowId: string;
      value: unknown;
      collaborative?: Record<string, unknown>;
      creationTime: number;
    }
  | { content: "deleted"; table: string; rowId: string };

/**
 * Each row the batch writes as the write left it: its plain fields, and apart from them the
 * collaborative values the mutation wrote, which a refused write's revision restores.
 */
export function afterImages(
  batch: WriteBatch,
  tables: ReadonlyMap<string, TableDef>,
  written: Iterable<{ table: string; id: string; field: string; value: unknown }> = [],
): AfterImage[] {
  const key = (table: string, id: string) => `${table}\u0000${id}`;
  const collaborative = new Map<string, Record<string, unknown>>();
  for (const { table, id, field, value } of written) {
    const fields = collaborative.get(key(table, id)) ?? {};
    fields[field] = Value.json(value);
    collaborative.set(key(table, id), fields);
  }
  const candidates = new Map<string, AfterImage>();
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
  private readonly points = new Map<string, BaseVersion>();
  /** Each collaborative field the mutation writes, which no merge witness names. */
  private readonly unwitnessed = new Set<string>();

  table(): void {}

  range(): void {}

  point(base: BaseVersion): void {
    const key = `${base.table}\u0000${base.id}`;
    const prior = this.points.get(key);
    if (prior === undefined) {
      this.points.set(key, base);
      return;
    }
    for (const witness of base.merge) {
      if (!prior.merge.some(({ field }) => field === witness.field)) prior.merge.push(witness);
    }
  }

  written(table: string, id: string, field: string): void {
    this.unwitnessed.add(`${table}\u0000${id}\u0000${field}`);
  }

  /** Every row whose collaborative fields the mutation read, as the push envelope carries it. */
  witnesses(): Array<{ table: string; rowId: string; merge: BaseVersion["merge"] }> {
    return [...this.points.values()].flatMap(({ table, id, merge }) => {
      const read = merge.filter(
        ({ field }) => !this.unwitnessed.has(`${table}\u0000${id}\u0000${field}`),
      );
      return read.length === 0 ? [] : [{ table, rowId: id, merge: read }];
    });
  }
}
