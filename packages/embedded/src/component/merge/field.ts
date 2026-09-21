import { WIRE_CHECKPOINT_MAX_BYTES } from "../../contract/generated";
import { Blobs } from "../blob";
import type { Doc, MutationCtx, QueryCtx } from "../server";
import { read as readTime } from "../time";
import { Checkpoints } from "./checkpoint";
import { Effects } from "./effect";
import { FieldEngine, type MergeKind } from "./engine";
import { Lineage } from "./lineage";

type Field = Doc<"fields">;
type Address = { table: string; rowId: string; field: string };

export const MAX_MERGE_FIELDS_PER_ROW = 64;

/** The collaborative fields of the application's rows, one row per field and epoch. */
export class Fields<Ctx extends QueryCtx = QueryCtx> {
  constructor(private readonly ctx: Ctx) {}

  read(at: Address): Promise<Field | null> {
    return this.ctx.db
      .query("fields")
      .withIndex("by_table_and_rowid_and_field", (q) =>
        q.eq("table", at.table).eq("rowId", at.rowId).eq("field", at.field),
      )
      .unique();
  }

  /** A row's fields, or `undefined` when there are more than a row may hold. */
  async list(table: string, rowId: string): Promise<Field[] | undefined> {
    const fields = await this.ctx.db
      .query("fields")
      .withIndex("by_table_and_rowid_and_field", (q) => q.eq("table", table).eq("rowId", rowId))
      .take(MAX_MERGE_FIELDS_PER_ROW + 1);
    return fields.length > MAX_MERGE_FIELDS_PER_ROW ? undefined : fields;
  }

  /** The field as the public merge API describes it. */
  async value(field: Field) {
    const checkpoint = await new Checkpoints(this.ctx).latest(field);
    const blob = checkpoint?.blobId ? await this.ctx.db.get("blobs", checkpoint.blobId) : null;
    return {
      table: field.table,
      rowId: field.rowId,
      field: field.field,
      kind: field.kind,
      epoch: field.epoch,
      detached: field.detached,
      compaction:
        checkpoint?.state === "requested"
          ? { state: "pending" as const }
          : checkpoint?.state === "ready" && blob
            ? { state: "complete" as const, bytes: blob.bytes }
            : checkpoint?.state === "failed"
              ? {
                  state: "failed" as const,
                  failure: checkpoint.failure ?? "merge compaction failed.",
                }
              : undefined,
    };
  }

  /**
   * The field's current state folded into one snapshot: its ready checkpoint restored with the
   * clock it was folded with, and every effect applied since. Reads the tail, so it belongs to
   * paths that need the whole value at once — a revision, a fold — not to a push. `due` is
   * consulted once the tail is known and before any bytes are imported: a fold that is not due
   * costs its reads alone, with `bytes` null and the engine empty.
   */
  async fold(
    field: Field,
    bounds: { chunks: number; effects: number },
    due?: (base: { checkpointBytes: number; tail: number; tailBytes: number }) => boolean,
  ): Promise<{
    engine: FieldEngine;
    bytes: Uint8Array<ArrayBuffer> | null;
    through: bigint | undefined;
    tail: number;
    tailBytes: number;
  }> {
    const checkpoints = new Checkpoints(this.ctx);
    const checkpoint = await checkpoints.read(field);
    const tail = await new Effects(this.ctx).tail(
      field,
      checkpoint?.throughCursor,
      bounds.effects + 1,
    );
    if (tail.length > bounds.effects)
      throw new Error("merge field tail exceeds its bounded source.");
    const applied = tail.map((effect) => ({ bytes: effect.bytes, cursor: Effects.cursor(effect) }));
    const tailBytes = applied.reduce((total, effect) => total + effect.bytes.byteLength, 0);
    const engine = new FieldEngine();
    if (
      due !== undefined &&
      !due({ checkpointBytes: checkpoint?.bytes ?? 0, tail: tail.length, tailBytes })
    ) {
      return { engine, bytes: null, through: undefined, tail: tail.length, tailBytes };
    }
    if (checkpoint?.blobId) {
      const chunks = await new Blobs(this.ctx).chunks(checkpoint.blobId, bounds.chunks);
      if (chunks === undefined)
        throw new Error("merge field checkpoint exceeds its bounded source.");
      engine.importCheckpoint(Blobs.join(chunks), checkpoints.clock(checkpoint));
    }
    let through = checkpoint?.throughCursor;
    for (const effect of applied) {
      engine.import(effect.bytes);
      through = effect.cursor;
    }
    return {
      engine,
      bytes: engine.snapshot(WIRE_CHECKPOINT_MAX_BYTES),
      through,
      tail: tail.length,
      tailBytes,
    };
  }

  async create(
    this: Fields<MutationCtx>,
    at: Address,
    kind: MergeKind,
    epoch: number,
  ): Promise<Field> {
    const id = await this.ctx.db.insert("fields", {
      key: JSON.stringify([at.table, at.rowId, at.field]),
      ...at,
      kind,
      epoch,
      detached: false,
      createdAt: readTime(),
      updatedAt: readTime(),
    });
    const field = await this.ctx.db.get("fields", id);
    if (!field) throw new Error("Created merge field was not readable.");
    return field;
  }

  /** Detach every field of each deleted row; the history stays for the revisions that reference it. */
  async detach(
    this: Fields<MutationCtx>,
    changes: readonly { op: "put" | "del"; table: string; rowId: string }[],
  ): Promise<void> {
    for (const change of changes) {
      if (change.op !== "del") continue;
      const fields = await this.list(change.table, change.rowId);
      if (fields === undefined) {
        throw new Error(
          `Embedded delete accepts at most ${MAX_MERGE_FIELDS_PER_ROW} merge fields per row.`,
        );
      }
      for (const field of fields) {
        if (!field.detached) {
          await this.ctx.db.patch("fields", field._id, { detached: true, updatedAt: readTime() });
        }
      }
    }
  }

  /**
   * Delete up to `limit` rows of one epoch's history — its effects, then its checkpoints — and,
   * for the field's own detached epoch, the field row last.
   */
  async remove(
    this: Fields<MutationCtx>,
    field: Field,
    epoch: number,
    limit: number,
  ): Promise<{ deleted: number; isDone: boolean }> {
    const historical = epoch < field.epoch;
    if (!historical && (!field.detached || field.epoch !== epoch)) {
      throw new Error("Only the expected detached merge epoch can be removed.");
    }
    const effects = await new Effects(this.ctx).remove(field._id, epoch, limit);
    if (!effects.isDone) return effects;
    let { deleted } = effects;
    const checkpoints = new Checkpoints(this.ctx);
    while (deleted < limit) {
      const [checkpoint] = await this.ctx.db
        .query("checkpoints")
        .withIndex("by_fieldid_and_epoch_and_throughcursor", (q) =>
          q.eq("fieldId", field._id).eq("epoch", epoch),
        )
        .take(1);
      if (!checkpoint) {
        if (historical) return { deleted, isDone: true };
        await new Lineage(this.ctx).ensure(field, field.epoch + 1);
        await this.ctx.db.delete("fields", field._id);
        return { deleted: deleted + 1, isDone: true };
      }
      const result = await checkpoints.remove(checkpoint, limit - deleted);
      if (!result) {
        throw new Error("Cannot remove a merge checkpoint referenced by a retained revision.");
      }
      deleted += result.deleted;
      if (!result.isDone) return { deleted, isDone: false };
    }
    return { deleted, isDone: false };
  }
}
