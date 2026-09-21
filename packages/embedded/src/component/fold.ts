import { Blobs } from "./blob";
import { ClockSnapshot } from "./merge/engine";
import { Fields } from "./merge/field";
import type { Id, MutationCtx, QueryCtx } from "./server";

const MIN_FOLD_TAIL_EFFECTS = 4;

/**
 * Folding a field's tail into a checkpoint, off the push path. A push only appends and schedules
 * a fold when a group lands at a fold height; the fold reads the base and the tail at one
 * snapshot and writes the checkpoint through a mutation that reads nothing a push writes, so
 * neither conflicts with the other. A fold another fold overtook writes nothing.
 */
export class Fold<Ctx extends QueryCtx = QueryCtx> {
  constructor(private readonly ctx: Ctx) {}

  /** Whether a tail has grown enough, relative to the base it stands on, to pay for a rewrite. */
  static due(
    this: void,
    base: { checkpointBytes: number; tail: number; tailBytes: number },
  ): boolean {
    if (base.tail < MIN_FOLD_TAIL_EFFECTS) return false;
    return base.tailBytes * base.tail >= 2 * base.checkpointBytes;
  }

  /** The field folded at one snapshot, or `null` when there is nothing due to fold. */
  async read(fieldId: Id<"fields">, epoch: number) {
    const field = await this.ctx.db.get("fields", fieldId);
    if (!field || field.detached || field.epoch !== epoch) return null;
    const folded = await new Fields(this.ctx).fold(field, Fold.due);
    const bytes = folded.imported ? folded.engine.snapshot() : null;
    if (
      bytes === null ||
      folded.through === undefined ||
      folded.through === folded.checkpoint?.throughCursor
    )
      return null;
    return {
      bytes: bytes.buffer,
      clock: ClockSnapshot.encode(folded.engine.exportClock()),
      through: folded.through,
      supersedes: folded.checkpoint?._id ?? null,
    };
  }

  /** Write the folded checkpoint over the one it read, unless another fold moved the field first. */
  async write(
    this: Fold<MutationCtx>,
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
    const fields = new Fields(this.ctx);
    const current = await fields.checkpoint(field);
    if ((current?._id ?? null) !== args.supersedes) return;
    const blobId = await new Blobs(this.ctx).write(args.chunks, args.hash);
    if (blobId === null) return;
    await fields.checkpointWrite(field, {
      throughCursor: args.throughCursor,
      blobId,
      bytes: args.chunks.reduce((total, chunk) => total + chunk.bytes.byteLength, 0),
      hash: args.hash,
      clock: args.clock,
    });
    if (current) {
      const superseded = await this.ctx.db.get("blobs", current.blobId);
      await fields.checkpointRemove(current, (superseded?.chunks ?? 0) + 2);
    }
  }
}
