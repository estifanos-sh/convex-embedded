import { Lineage as lineage, unhex } from "../../merge/identity";
import { Blobs } from "../blob";
import {
  MAX_MERGE_FIELDS_PER_ROW,
  MAX_SOURCE_BYTES,
  MAX_SOURCE_CHECKPOINT_CHUNKS,
  MAX_SOURCE_EFFECTS,
  type Doc,
  type Id,
  type MutationCtx,
  type QueryCtx,
} from "../server";
import { read as readTime } from "../time";
import { Effects } from "./effect";
import { FieldEngine, type MergeKind } from "./engine";

const MIN_FOLD_TAIL_EFFECTS = 4;

type Field = Doc<"fields">;
type Checkpoint = Doc<"checkpoints">;
type Address = { table: string; rowId: string; field: string };
type Settlement = {
  mutationId: string;
  inserts: readonly { ordinal: number; table: string; id: string }[];
};

/**
 * The collaborative fields of the application's rows, one row per field and epoch, with the
 * folded checkpoint each epoch stands on and the lineage that names a field across its epochs.
 */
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

  /** Whether the field holds any causal state in its epoch: a checkpoint, or one placed group. */
  async occupied(field: Field): Promise<boolean> {
    const [checkpoint, group] = await Promise.all([
      this.checkpoint(field),
      this.ctx.db
        .query("groups")
        .withIndex("by_fieldid_and_epoch_and_groupid", (q) =>
          q.eq("fieldId", field._id).eq("epoch", field.epoch),
        )
        .first(),
    ]);
    return checkpoint !== undefined || group !== null;
  }

  /** The checkpoint furthest along the field's epoch, or `undefined` before its first fold. */
  async checkpoint(field: Field): Promise<Checkpoint | undefined> {
    const [checkpoint] = await this.ctx.db
      .query("checkpoints")
      .withIndex("by_fieldid_and_epoch_and_throughcursor", (q) =>
        q.eq("fieldId", field._id).eq("epoch", field.epoch),
      )
      .order("desc")
      .take(1);
    return checkpoint;
  }

  /** A checkpoint as the wire carries it. */
  static manifest(this: void, checkpoint: Checkpoint) {
    return {
      id: checkpoint._id,
      epoch: checkpoint.epoch,
      bytes: checkpoint.bytes,
      hash: checkpoint.hash,
      ...(checkpoint.throughCursor === undefined
        ? {}
        : { throughCursor: Effects.encode(checkpoint.throughCursor) }),
    };
  }

  /**
   * The field's state folded into one engine — its checkpoint restored with the clock it was
   * folded with, then every effect since — under one transaction's bounds. `due` is consulted
   * once the tail is known and before any bytes are imported, so a fold that is not due costs its
   * reads alone.
   */
  async fold(
    field: Field,
    due?: (base: { checkpointBytes: number; tail: number; tailBytes: number }) => boolean,
  ) {
    const checkpoint = await this.checkpoint(field);
    const chunks = async () =>
      checkpoint === undefined
        ? []
        : await new Blobs(this.ctx).chunks(checkpoint.blobId, MAX_SOURCE_CHECKPOINT_CHUNKS);
    // Due-ness is decided from the checkpoint row's size, so a fold that is not due reads the tail
    // alone; a fold that always imports reads the chunks and the tail in one round.
    const [eager, tail] = await Promise.all([
      due === undefined ? chunks() : undefined,
      new Effects(this.ctx).tail(field, checkpoint?.throughCursor, MAX_SOURCE_EFFECTS + 1),
    ]);
    if (tail.length > MAX_SOURCE_EFFECTS) {
      throw new Error("merge field tail exceeds its bounded source.");
    }
    const tailBytes = tail.reduce((total, effect) => total + effect.bytes.byteLength, 0);
    const checkpointBytes = checkpoint?.bytes ?? 0;
    const bytes = checkpointBytes + tailBytes;
    if (bytes > MAX_SOURCE_BYTES) throw new Error("merge field bytes exceed its bounded source.");
    const engine = new FieldEngine();
    const imported = due?.({ checkpointBytes, tail: tail.length, tailBytes }) ?? true;
    if (imported) {
      const source = eager ?? (await chunks());
      if (source === undefined) {
        throw new Error("merge field checkpoint exceeds its bounded source.");
      }
      if (checkpoint !== undefined) engine.importCheckpoint(Blobs.join(source), checkpoint.clock);
      for (const effect of tail) engine.replay(effect.bytes);
    }
    // An effect this transaction appended holds the commit-timestamp placeholder until commit: it
    // is part of the field the next effect stands on, but no cursor a checkpoint may record.
    const last = tail.findLast((effect) => typeof effect.appendCursor === "bigint");
    const through = last === undefined ? checkpoint?.throughCursor : Effects.cursor(last);
    return { engine, imported, checkpoint, tail: tail.length, bytes, through };
  }

  /**
   * A field's tail folded into a checkpoint, off the push path. A push only appends and schedules
   * a fold when a group lands at a fold height; the fold reads the base and the tail at one
   * snapshot and writes the checkpoint through a mutation that reads nothing a push writes, so
   * neither conflicts with the other. A fold another fold overtook writes nothing. The field is
   * folded at one snapshot, or `null` when nothing is due to fold.
   */
  async foldRead(fieldId: Id<"fields">, epoch: number) {
    const field = await this.ctx.db.get("fields", fieldId);
    if (!field || field.detached || field.epoch !== epoch) return null;
    // A tail has to grow enough, relative to the base it stands on, to pay for a rewrite.
    const folded = await this.fold(
      field,
      (base) =>
        base.tail >= MIN_FOLD_TAIL_EFFECTS &&
        base.tailBytes * base.tail >= 2 * base.checkpointBytes,
    );
    const bytes = folded.imported ? folded.engine.snapshot() : null;
    if (
      bytes === null ||
      folded.through === undefined ||
      folded.through === folded.checkpoint?.throughCursor
    )
      return null;
    return {
      bytes: bytes.buffer,
      clock: folded.engine.exportClock(),
      through: folded.through,
      supersedes: folded.checkpoint?._id ?? null,
    };
  }

  /** Write the folded checkpoint over the one it read, unless another fold moved the field first. */
  async foldWrite(
    this: Fields<MutationCtx>,
    args: {
      fieldId: Id<"fields">;
      epoch: number;
      throughCursor: bigint;
      supersedes: Id<"checkpoints"> | null;
      hash: string;
      chunks: Array<{ bytes: ArrayBuffer; hash: string }>;
      clock: ArrayBuffer;
    },
  ): Promise<void> {
    const field = await this.ctx.db.get("fields", args.fieldId);
    if (!field || field.detached || field.epoch !== args.epoch) return;
    const current = await this.checkpoint(field);
    if ((current?._id ?? null) !== args.supersedes) return;
    const blobId = await new Blobs(this.ctx).write(args.chunks, args.hash);
    if (blobId === null) return;
    await this.checkpointWrite(field, {
      throughCursor: args.throughCursor,
      blobId,
      bytes: args.chunks.reduce((total, chunk) => total + chunk.bytes.byteLength, 0),
      hash: args.hash,
      clock: args.clock,
    });
    if (current) {
      const superseded = await this.ctx.db.get("blobs", current.blobId);
      await this.checkpointRemove(current, (superseded?.chunks ?? 0) + 2);
    }
  }

  async create(
    this: Fields<MutationCtx>,
    at: Address,
    kind: MergeKind,
    epoch: number,
  ): Promise<Field> {
    const id = await this.ctx.db.insert("fields", {
      table: at.table,
      rowId: at.rowId,
      field: at.field,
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
    rows: readonly { table: string; rowId: string }[],
  ): Promise<void> {
    for (const row of rows) {
      const fields = await this.list(row.table, row.rowId);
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

  checkpointWrite(
    this: Fields<MutationCtx>,
    field: Field,
    checkpoint: {
      throughCursor?: bigint;
      blobId: Id<"blobs">;
      bytes: number;
      hash: string;
      clock: ArrayBuffer;
    },
  ): Promise<Id<"checkpoints">> {
    const now = readTime();
    return this.ctx.db.insert("checkpoints", {
      fieldId: field._id,
      epoch: field.epoch,
      ...checkpoint,
      createdAt: now,
      updatedAt: now,
    });
  }

  /** Delete a checkpoint and, when nothing else holds its blob, the blob's chunks up to `limit` rows. */
  async checkpointRemove(
    this: Fields<MutationCtx>,
    checkpoint: Checkpoint,
    limit: number,
  ): Promise<{ deleted: number; isDone: boolean }> {
    const released = await new Blobs(this.ctx).remove(checkpoint.blobId, checkpoint._id, limit);
    if (!released.isDone || released.deleted >= limit) return { ...released, isDone: false };
    await this.ctx.db.delete("checkpoints", checkpoint._id);
    return { deleted: released.deleted + 1, isDone: true };
  }

  /** The field's lineage row, keyed by its final identity; `null` for a field never seen. */
  async #lineage(at: Address) {
    const { table, rowId, field } = at;
    const finalKey = await lineage.key({ kind: "final", table, rowId, field });
    const prior = await this.ctx.db
      .query("lineages")
      .withIndex("by_finalkey", (q) => q.eq("finalKey", finalKey))
      .unique();
    return { finalKey, prior };
  }

  /**
   * The field's canonical lineage key. A field of a row a replica inserted is canonical under the
   * provisional key its insertion derives, whenever the field is first written, because that is
   * the key its creator authored under while offline. Any other field is canonical under its
   * final key.
   */
  async canonical(at: Address): Promise<string> {
    const { finalKey, prior } = await this.#lineage(at);
    return prior?.key ?? (await this.#provisional(at)) ?? finalKey;
  }

  /** The final key the field's address derives, which a replica can derive itself. */
  final(at: Address): Promise<string> {
    return lineage.key({ kind: "final", ...at });
  }

  /** Record who inserted a row, once, so each of its fields derives its provisional key. */
  async insert(
    this: Fields<MutationCtx>,
    row: { table: string; id: string; ordinal: number },
    mutationId: string,
  ): Promise<void> {
    const existing = await this.ctx.db
      .query("insertions")
      .withIndex("by_table_and_rowid", (q) => q.eq("table", row.table).eq("rowId", row.id))
      .unique();
    if (existing !== null) return;
    const identity = await lineage.identity(await this.ctx.auth.getUserIdentity());
    await this.ctx.db.insert("insertions", {
      table: row.table,
      rowId: row.id,
      identityKey: identity.slice(3),
      mutationId,
      ordinal: row.ordinal,
    });
  }

  /** The provisional key a replica-inserted row's field is canonical under, or `undefined`. */
  async #provisional(at: Address): Promise<string | undefined> {
    const insertion = await this.ctx.db
      .query("insertions")
      .withIndex("by_table_and_rowid", (q) => q.eq("table", at.table).eq("rowId", at.rowId))
      .unique();
    if (insertion === null) return undefined;
    const provisional = await lineage.provisional(
      unhex(insertion.identityKey),
      insertion.mutationId,
      insertion.ordinal,
      at.table,
      at.field,
    );
    return await lineage.key({ kind: "provisional", digest: unhex(provisional.slice(3)) });
  }

  /** The epoch a field's lineage stands at, or `undefined` for a field never seen. */
  async epoch(at: Address): Promise<number | undefined> {
    return (await this.#lineage(at)).prior?.epoch;
  }

  /**
   * Record the field's durable identity across its epochs: its final key, and the provisional key
   * a replica named it by before the row it belongs to was inserted.
   */
  async lineage(
    this: Fields<MutationCtx>,
    at: Address,
    epoch: number,
    settlement?: Settlement,
  ): Promise<void> {
    if (!Number.isSafeInteger(epoch) || epoch < 0)
      throw new Error("merge lineage epoch is invalid.");
    const { table, rowId, field } = at;
    const { finalKey, prior } = await this.#lineage(at);
    const insert = settlement?.inserts.find((row) => row.table === table && row.id === rowId);
    const key = (await this.#provisional(at)) ?? finalKey;
    if (prior) {
      if (insert !== undefined && prior.key !== key)
        throw new Error("merge field lineage cannot be rebound.");
      if (epoch < prior.epoch) throw new Error("merge field lineage epoch cannot go backwards.");
      if (epoch > prior.epoch) await this.ctx.db.patch("lineages", prior._id, { epoch });
      return;
    }
    const aliased = await this.ctx.db
      .query("lineages")
      .withIndex("by_key", (q) => q.eq("key", key))
      .unique();
    if (aliased) throw new Error("merge provisional lineage already resolves to another field.");
    await this.ctx.db.insert("lineages", { key, finalKey, table, rowId, field, epoch });
  }
}
