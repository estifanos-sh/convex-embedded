import { Writer } from "../../sequence/id";
import { type Record, writeMinted } from "../../sequence/op";
import type { Kind } from "../../sequence/schema";
import type { QueryCtx } from "../server";
import type { Linked, LinkedRead, Rows } from "./answers";
import type { Span } from "./folds";
import { Base } from "./base";
import type { Folded } from "./branch";
import { Fields } from "./fields";
import { Lineage } from "./lineage";
import { Tops } from "./tops";
import type { Seqs } from "../../../../../docs/spec/storage/component/rendered.md";

/**
 * What a record's handler reads of collaborative fields ({@link Seqs}): each row's
 * lineage, and each field's `B` at the seq the device's run read it at (`bases`, by `fieldRef`),
 * with the writer's pending records folded on: reads of immutable documents. A field the device's
 * run did not read, which only a run reading otherwise than its device's reads, stands at its head
 * as `standing` read it on the push's snapshot, and a read-ahead (no `heads`) leaves it to the run;
 * only a head the call itself started is read here. A field no head row holds yet is empty at seq 0.
 */
export class Reads {
  constructor(
    private readonly db: QueryCtx["db"],
    private readonly base: Base,
    private readonly writer: Writer,
    private readonly bases: ReadonlyMap<string, number>,
    /** The records of the batch read before, as they merge when their pushes run. */
    private readonly batch: Map<string, Folded[]> = new Map(),
    /** Each row's lineage id the batch read before, by table and row id. */
    private readonly lineages: Map<string, string> = new Map(),
    /**
     * The head's seq of each field the batch read at its head, by `fieldRef`; none for a
     * read-ahead, which reads no field at its head.
     */
    private readonly heads: Map<string, number | null> | undefined,
    /** The record's `since` and counter: the writer's records a text's `B` folds. */
    private readonly span?: Span,
    /** The fields the record writes, by `fieldRef`: their `B` carries every page it read. */
    private readonly writes: ReadonlySet<string> = new Set(),
  ) {}

  /** The fields `record` writes, by `fieldRef`. */
  static writes(this: void, record: Record): Set<string> {
    return new Set(record.fields.map(({ field }) => new TextDecoder().decode(field)));
  }

  /** The `B` of each field of `rows`. */
  async read(rows: Rows): Promise<LinkedRead> {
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
        const read = fields.flatMap(({ field, kind }) => {
          const ref = Lineage.ref(table, lineage, field);
          return this.heads === undefined && !this.bases.has(ref) ? [] : [{ field, kind, ref }];
        });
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

  async #field(ref: string, kind: Kind | undefined): Promise<Linked> {
    let base = this.bases.get(ref);
    const span: Span | undefined =
      base === undefined && this.span !== undefined ? { ...this.span, head: true } : this.span;
    if (base === undefined) {
      let head = this.heads?.get(ref);
      if (head === undefined) {
        head = (await new Fields(this.db).row(ref))?.seq ?? null;
        this.heads?.set(ref, head);
      }
      if (head === null) return Base.empty(kind);
      base = head;
    } else if (base === 0 && !(await new Tops(this.db, ref).held())) return Base.empty(kind);
    return this.base.seal(
      this.writer.bytes,
      ref,
      await this.base.read(
        ref,
        kind,
        this.writer.bytes,
        base,
        this.batch,
        span,
        this.writes.has(ref),
      ),
    );
  }

  /**
   * Take `record`'s writes of the fields `read` holds as merged, so the `B` a later record of the
   * batch reads stands on them, as the record rows its push writes when it merges.
   */
  merged(record: Record, read: LinkedRead): void {
    const based = new Map(
      read.flatMap((row) => row.fields.map((field) => [field.ref, field.base])),
    );
    let clock = record.clock;
    for (const write of record.fields) {
      const ref = new TextDecoder().decode(write.field);
      const held = based.get(ref);
      // A write is resolved whether or not the record read the field (a blind write, or the
      // insert that starts it), and a later batch-mate's `B` folds it either way.
      if (write.edits.kind === "resolved") {
        const mates = this.batch.get(ref) ?? [];
        mates.push({
          counter: record.counter,
          base: write.base,
          pin: held?.pin ?? write.base,
          edits: write.edits.edits,
          clock,
          merged: true,
        });
        this.batch.set(ref, mates);
      }
      clock += writeMinted(write);
    }
  }
}
