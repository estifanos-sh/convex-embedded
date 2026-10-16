import { type Infer, v } from "convex/values";

import { Writer } from "../../sequence/id";
import { positionalEdits, type Record, writeMinted } from "../../sequence/op";
import type { Kind } from "../../sequence/schema";
import type { QueryCtx } from "../server";
import { type Based, baseValidator } from "./answers";
import type { Span } from "./folds";
import { Base, type Batched, batchedKey } from "./base";
import { Bytes } from "./bytes";
import { Fields } from "./fields";
import { Lineage } from "./lineage";
import { Owns } from "./owns";

/** Rows whose collaborative fields a handler reads, each field with its declared kind. */
export const rowsValidator = v.array(
  v.object({
    table: v.string(),
    rowId: v.string(),
    fields: v.array(v.object({ field: v.string(), kind: v.optional(v.any()) })),
  }),
);
export type Rows = Infer<typeof rowsValidator>;

/** The seq each field a device's run read stands on, by `fieldRef`. */
export const basesValidator = v.array(v.object({ ref: v.string(), base: v.number() }));

/** Each row's lineage and its fields' `B`, as a record's handler reads them. */
export const readValidator = v.array(
  v.object({
    table: v.string(),
    rowId: v.string(),
    lineage: v.string(),
    fields: v.array(v.object({ field: v.string(), ref: v.string(), base: baseValidator })),
  }),
);
export type Read = Infer<typeof readValidator>;

/**
 * What a record's handler reads of collaborative fields (protocol §4.2): each row's lineage, and
 * each field's `B` at the seq the device's run read it at (`bases`, by `fieldRef`), with the
 * writer's pending records folded on: reads of immutable documents. A field the device's run did
 * not read, which only a run reading otherwise than its device's reads, stands at its head, whose
 * row the sequencer writes: only that read can meet a batch. A field no head row holds yet is
 * empty at seq 0.
 */
export class Reads {
  constructor(
    private readonly db: QueryCtx["db"],
    private readonly base: Base,
    private readonly writer: Writer,
    private readonly bases: ReadonlyMap<string, number>,
    private readonly pending: readonly number[],
    /** The records of the batch read before, as they merge when their pushes run. */
    private readonly batch: Map<string, Batched> = new Map(),
    /** Each row's lineage id the batch read before, by table and row id. */
    private readonly lineages: Map<string, string> = new Map(),
    /** The head's seq of each field the batch read at its head, by `fieldRef`. */
    private readonly heads: Map<string, number | null> = new Map(),
    /** The record's `since` and counter: the writer's records a text's `B` folds. */
    private readonly span?: Span,
  ) {}

  /** The `B` of each field of `rows`. */
  async read(rows: Rows): Promise<Read> {
    const key = (table: string, rowId: string) => `${table}\u0000${rowId}`;
    const unread = rows.filter(({ table, rowId }) => !this.lineages.has(key(table, rowId)));
    const found = await new Lineage(this.db).of(
      unread.map(({ table, rowId }) => ({ table, id: rowId })),
    );
    unread.forEach(({ table, rowId }, at) =>
      this.lineages.set(key(table, rowId), found[at] ?? rowId),
    );
    return await Promise.all(
      rows.map(async ({ table, rowId, fields }) => {
        const lineage = this.lineages.get(key(table, rowId)) ?? rowId;
        const read = fields.map(({ field, kind }) => ({
          field,
          kind,
          ref: Lineage.ref(table, lineage, field),
        }));
        return {
          table,
          rowId,
          lineage,
          fields: await Promise.all(
            read.map(async ({ field, kind, ref }) => ({
              field,
              ref,
              base: await this.#field(ref, kind),
            })),
          ),
        };
      }),
    );
  }

  async #field(ref: string, kind: Kind | undefined): Promise<Based> {
    let base = this.bases.get(ref);
    if (base === undefined) {
      let head = this.heads.get(ref);
      if (head === undefined) {
        head = (await new Fields(this.db).row(ref))?.seq ?? null;
        this.heads.set(ref, head);
      }
      if (head === null) return Base.empty(kind);
      base = head;
    }
    return await this.base.read(
      ref,
      kind,
      this.writer.bytes,
      base,
      this.pending,
      this.batch,
      true,
      this.span,
    );
  }

  /**
   * Take `record`'s writes of the fields `read` holds as merged, so the `B` a later record of the
   * batch reads stands on them, as the record rows its push writes when it merges.
   */
  merged(record: Record, read: Read): void {
    const based = new Map(
      read.flatMap((row) => row.fields.map((field) => [field.ref, field.base])),
    );
    let clock = record.clock;
    for (const write of record.fields) {
      const ref = new TextDecoder().decode(write.field);
      const held = based.get(ref);
      const key = batchedKey(record.counter, ref);
      // A text's write is resolved whether or not the record read the field (a blind write, or
      // the insert that starts it), and a later batch-mate's `B` folds it either way.
      if (write.edits.kind === "resolved")
        this.batch.set(key, {
          kind: "text",
          folded: {
            counter: record.counter,
            base: write.base,
            pin: held?.pin ?? write.base,
            edits: write.edits.edits,
          },
        });
      else if (held !== undefined && held.text === undefined)
        this.batch.set(key, {
          kind: "state",
          own: {
            counter: record.counter,
            base: write.base,
            clock,
            writer: this.writer,
            edits: positionalEdits(write.edits),
            fixes: held.fixes === undefined ? [] : Owns.parse(Bytes.of(held.fixes)),
          },
        });
      clock += writeMinted(write);
    }
  }
}
