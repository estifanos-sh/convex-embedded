import type { Infer } from "convex/values";

import { currentRuntime } from "../contract/wire";
import { hashDocument } from "../lib/hash";
import { Effects, LISTED_TAIL, OPENED_TAIL } from "./merge/effect";
import { Fields } from "./merge/field";
import type { pullMergeValidator, rowInputValidator } from "./model";
import { MAX_MERGE_FIELDS_PER_ROW, MAX_ROWS, type Id, type QueryCtx } from "./server";

type Runtime = Parameters<typeof currentRuntime>[0];
type Row = Infer<typeof rowInputValidator>;
type Manifest = Infer<typeof pullMergeValidator>;
type FieldRequest = { table: string; rowId: string; field: string; epoch: number };

const MAX_PULL_MERGE_PAYLOADS = 512;
const MAX_PULL_CHECKPOINT_CHUNKS = 16;

/** What a replica pulls: a query's rows with their fields' manifests, and the history behind them. */
export class Pull {
  readonly #fields: Fields;
  readonly #effects: Effects;

  constructor(private readonly ctx: QueryCtx) {
    this.#fields = new Fields(ctx);
    this.#effects = new Effects(ctx);
  }

  async read(runtime: Runtime, rows: readonly Row[]) {
    if (rows.length > MAX_ROWS) throw new Error("Embedded pull exceeds its bounded row window.");
    currentRuntime(runtime);
    const key = (row: { table: string; rowId: string }) => `${row.table} ${row.rowId}`;
    const current = new Map(rows.map((row) => [key(row), row]));
    const members = [...current.values()]
      .map(({ table, rowId }) => ({ table, rowId }))
      .sort((left, right) => (key(left) < key(right) ? -1 : key(left) > key(right) ? 1 : 0));
    const changes = await Promise.all(
      [...current.values()].map(async (row) => ({
        op: "put" as const,
        table: row.table,
        rowId: row.rowId,
        fields: row.fields,
        plainHash: await hashDocument(row.fields, row.mergeFields),
      })),
    );
    return { members, changes, merge: await this.#merge(rows) };
  }

  /** One page of a field's log past `cursor`, or `stale` when the field is not at `epoch`. */
  async causal(request: FieldRequest & { cursor: string | null }) {
    const field = await this.#fields.read(request);
    if (!field || field.detached || field.epoch !== request.epoch)
      return { kind: "stale" as const };
    return await this.#effects.page(field, this.#cursor(request.cursor), MAX_PULL_MERGE_PAYLOADS);
  }

  /**
   * A checkpoint's chunks, then the effects past it: `cursor` names where the read is in that
   * sequence, and `null` starts it. `stale` when the checkpoint or its field has moved on.
   */
  async checkpoint(
    request: FieldRequest & { checkpointId: Id<"checkpoints">; cursor: string | null },
  ) {
    const [checkpoint, field] = await Promise.all([
      this.ctx.db.get("checkpoints", request.checkpointId),
      this.#fields.read(request),
    ]);
    if (
      !checkpoint ||
      !field ||
      field.detached ||
      field._id !== checkpoint.fieldId ||
      field.epoch !== request.epoch ||
      checkpoint.epoch !== request.epoch
    )
      return { kind: "stale" as const };
    const manifest = Fields.manifest(checkpoint);
    const cursor = request.cursor ?? "chunks:0";
    if (cursor.startsWith("chunks:")) {
      const ordinal = Number(cursor.slice("chunks:".length));
      if (!Number.isSafeInteger(ordinal) || ordinal < 0)
        throw new Error("merge checkpoint chunk cursor is invalid.");
      const page = await this.ctx.db
        .query("chunks")
        .withIndex("by_blobid_and_ordinal", (q) =>
          ordinal === 0
            ? q.eq("blobId", checkpoint.blobId)
            : q.eq("blobId", checkpoint.blobId).gt("ordinal", ordinal - 1),
        )
        .take(MAX_PULL_CHECKPOINT_CHUNKS + 1);
      const chunks = page.slice(0, MAX_PULL_CHECKPOINT_CHUNKS);
      if (chunks.some((chunk, index) => chunk.ordinal !== ordinal + index))
        return { kind: "stale" as const };
      return {
        checkpoint: manifest,
        chunks: chunks.map(({ ordinal, bytes, hash }) => ({ ordinal, bytes, hash })),
        effects: [],
        continueCursor:
          page.length > chunks.length
            ? `chunks:${ordinal + chunks.length}`
            : `effects:${manifest.throughCursor ?? ""}`,
        isDone: false,
      };
    }
    const after = cursor.startsWith("effects:") ? cursor.slice("effects:".length) : cursor;
    const floor = after === "" ? checkpoint.throughCursor : this.#cursor(after);
    return {
      checkpoint: manifest,
      chunks: [],
      ...(await this.#effects.page(field, floor, MAX_PULL_MERGE_PAYLOADS)),
    };
  }

  #cursor(cursor: string | null): bigint | undefined {
    if (cursor === null) return undefined;
    const parsed = Effects.decode(cursor);
    if (parsed === undefined) throw new Error("merge cursor is not a commit timestamp.");
    return parsed;
  }

  /**
   * Each row's field manifests. A field the query did not disclose is `lazy`: it names the
   * field's epoch and kind so a replica can hold the field, and carries neither its checkpoint,
   * its live cursor, nor its recent effects.
   */
  async #merge(rows: readonly Row[]): Promise<Manifest[]> {
    if (rows.some((row) => row.mergeFields.length > MAX_MERGE_FIELDS_PER_ROW)) {
      throw new Error(
        `Embedded pull accepts at most ${MAX_MERGE_FIELDS_PER_ROW} merge fields per row.`,
      );
    }
    const manifests = await Promise.all(
      rows.flatMap((row) =>
        row.mergeFields.map(async (fieldName): Promise<Manifest | undefined> => {
          const field = await this.#fields.read({ ...row, field: fieldName });
          if (!field || field.detached) return undefined;
          const address = {
            table: field.table,
            rowId: field.rowId,
            field: field.field,
            kind: field.kind,
            epoch: field.epoch,
            lineage: await this.#fields.canonical(field),
          };
          if (row.disclosedFields !== undefined && !row.disclosedFields.includes(fieldName)) {
            return { ...address, lazy: true };
          }
          const checkpoint = await this.#fields.checkpoint(field);
          const tail = await this.#effects.whole(
            field,
            checkpoint?.throughCursor,
            row.openedFields?.includes(fieldName) ? OPENED_TAIL : LISTED_TAIL,
          );
          return {
            ...address,
            ...(checkpoint === undefined ? {} : { checkpoint: Fields.manifest(checkpoint) }),
            ...tail,
          };
        }),
      ),
    );
    return manifests.filter((manifest) => manifest !== undefined);
  }
}
