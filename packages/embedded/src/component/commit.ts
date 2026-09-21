import { ConvexError, type Infer, type Value } from "convex/values";

import { bytesHash } from "../lib/hash";
import { internal } from "./_generated/api";
import {
  MAX_CHANGES,
  MAX_MATERIALIZE_FIELDS,
  MAX_SOURCE_BYTES,
  MAX_SOURCE_CHECKPOINT_CHUNKS,
  MAX_SOURCE_EFFECTS,
  SEED_ACTOR,
} from "./bounds";
import { Blobs } from "./blob";
import { Ledger } from "./ledger";
import { Checkpoints } from "./merge/checkpoint";
import { Clock } from "./merge/clock";
import { Effects } from "./merge/effect";
import { FieldEngine, Update } from "./merge/engine";
import { Fields } from "./merge/field";
import { Lineage } from "./merge/lineage";
import {
  authoritativeChange,
  type commitRequestValidator,
  type mergeEffectValidator,
  type settlementValidator,
} from "./model";
import { Replicas } from "./replica";
import { Revisions } from "./revision";
import type { Doc, Id, MutationCtx } from "./server";
import { read as readTime } from "./time";
import { Witness } from "./witness";

type Field = Doc<"fields">;
type Request = Infer<typeof commitRequestValidator>;
type Settlement = Infer<typeof settlementValidator>;
type MergeEffect = Infer<typeof mergeEffectValidator>;
type Target = { table: string; rowId: string };

/** Every group placed at a multiple of this height asks the deployment to fold the field. */
const FOLD_EVERY_HEIGHT = 32n;
const MAX_FILES = 1_024;
const MAX_MERGE_PAYLOAD_BYTES = 1_048_576;

/**
 * One replicated mutation's push: its settlement recorded against the replica's ledger, its
 * merge effects appended to their fields' logs, and its file references and retained revisions
 * written — or the settlement it already has when the push is a replay.
 */
export class Commit {
  #engine: FieldEngine | undefined;
  readonly #fields: Fields<MutationCtx>;
  readonly #effects: Effects<MutationCtx>;
  readonly #checkpoints: Checkpoints<MutationCtx>;
  readonly #blobs: Blobs<MutationCtx>;
  readonly #ledger: Ledger<MutationCtx>;
  readonly #lineage: Lineage;

  constructor(private readonly ctx: MutationCtx) {
    this.#fields = new Fields(ctx);
    this.#effects = new Effects(ctx);
    this.#checkpoints = new Checkpoints(ctx);
    this.#blobs = new Blobs(ctx);
    this.#ledger = new Ledger(ctx);
    this.#lineage = new Lineage(ctx);
  }

  async apply(request: Request): Promise<Settlement> {
    this.#bounds(request);
    // The fields the effects address are independent of the replay checks, so their rows are
    // read in the same round as the ledger rather than one round later, effect by effect.
    const fields = new Map<string, Promise<Field | null>>();
    if (request.kind === "apply") {
      for (const effect of request.merge) {
        const key = JSON.stringify([effect.table, effect.rowId, effect.field]);
        if (!fields.has(key)) fields.set(key, this.#fields.read(effect));
      }
    }
    const [, replayPrior, logicalPrior, token] = await Promise.all([
      new Replicas(this.ctx).progress(
        request.identity,
        request.replicaId,
        request.commitSeq,
        request.consumedSeq,
      ),
      this.#ledger.replay(request.identity, request.replayId),
      // A first attempt carries its mutation id as its replay id, and a retry only ever follows
      // a settled attempt, so the replay probe already finds any row this mutation has.
      request.replayId === request.settlement.mutationId
        ? null
        : this.#ledger.logical(request.identity, request.settlement.mutationId),
      this.#ledger.token(request.tokenHash),
      ...fields.values(),
    ]);
    if (token && token.fingerprint !== request.fingerprint) {
      throw new ConvexError({
        code: "EMBEDDED_REPLAY_TOKEN_REUSE",
        message: "Replay token was reused for a different mutation.",
      });
    }
    if (replayPrior) {
      const outcome = replayPrior.settlement.outcome;
      const same =
        replayPrior.logicalFingerprint === request.logicalFingerprint &&
        (replayPrior.fingerprint === request.fingerprint || outcome === "applied");
      if (!same) this.#reused(outcome);
      this.#duplicate(replayPrior.settlement, request);
    }
    if (logicalPrior) {
      if (logicalPrior.logicalFingerprint !== request.logicalFingerprint)
        this.#reused(logicalPrior.settlement.outcome);
      if (logicalPrior.settlement.outcome === "applied")
        this.#duplicate(logicalPrior.settlement, request);
    }

    if (request.kind === "apply") {
      if (request.verification.kind === "unsupported") {
        throw new ConvexError({
          code: "EMBEDDED_UNSUPPORTED_WITNESS",
          message: "The carried range witness cannot be reproduced by the current server.",
        });
      }
      if (request.verification.kind === "conflict") {
        throw new ConvexError({
          code: "EMBEDDED_CONFLICT",
          message: "An authoritative plain read changed after the local mutation ran.",
          targets: request.verification.targets,
          ...(request.verification.reason === undefined
            ? {}
            : { reason: request.verification.reason }),
        });
      }
      const targets = request.changes.map(({ table, rowId }) => ({ table, rowId }));
      await new Witness(this.ctx).assert(
        new Set(request.merge.map((effect) => effect.actorId)),
        request.verification.witnesses,
        targets,
      );
      await this.#fields.detach(request.changes);
      const folds = new Map<string, { fieldId: Id<"fields">; epoch: number }>();
      const ordinals = new Map<string, number>();
      const created = new Map<string, Field>();
      for (const effect of request.merge) {
        const key = JSON.stringify([effect.table, effect.rowId, effect.field]);
        const ordinal = ordinals.get(key) ?? 0;
        ordinals.set(key, ordinal + 1);
        const written = await this.#write(
          effect,
          ordinal,
          request.settlement,
          targets,
          created.get(key) ?? (await fields.get(key)) ?? null,
        );
        created.set(key, written.field);
        if (written.fold)
          folds.set(written.field._id, { fieldId: written.field._id, epoch: written.field.epoch });
      }
      for (const fold of folds.values()) {
        await this.ctx.scheduler.runAfter(0, internal.protocol.fold, fold);
      }
      await this.#files(request.files);
    }
    const revisions =
      request.kind === "failure"
        ? await this.#revisions(request.settlement, request.revisions)
        : [];
    const settlement: Settlement = {
      ...request.settlement,
      revisions: [...request.settlement.revisions, ...revisions],
      merge:
        request.kind === "apply"
          ? request.merge.map(({ effectId, table, rowId, field, kind, hash }) => ({
              effectId,
              table,
              rowId,
              field,
              kind,
              hash,
            }))
          : [],
      authoritative: request.changes.map(authoritativeChange),
    };
    if (settlement.outcome === "rebase") return settlement;
    await this.#ledger.write(request, settlement, token);
    return settlement;
  }

  #bounds(request: Request): void {
    if (request.changes.length > MAX_CHANGES) {
      throw new Error(`Embedded commit accepts at most ${MAX_CHANGES} row changes.`);
    }
    if (request.kind !== "apply") return;
    if (request.files.length > MAX_FILES) {
      throw new Error(`Embedded commit accepts at most ${MAX_FILES} file changes.`);
    }
    if (request.merge.length > MAX_SOURCE_EFFECTS)
      throw new Error("Embedded commit carries too many merge effects.");
    let bytes = 0;
    const ids = new Set<string>();
    const fields = new Set<string>();
    const actors = new Set<string>();
    for (const effect of request.merge) {
      if (ids.has(effect.effectId))
        throw new Error("Embedded commit carries a duplicate merge effect ID.");
      ids.add(effect.effectId);
      fields.add(JSON.stringify([effect.table, effect.rowId, effect.field]));
      actors.add(effect.actorId);
      bytes += effect.payload.byteLength;
    }
    if (
      bytes > MAX_MERGE_PAYLOAD_BYTES ||
      fields.size > MAX_MATERIALIZE_FIELDS ||
      actors.size > MAX_MATERIALIZE_FIELDS
    ) {
      throw new Error("Embedded commit exceeds its merge payload, field, or actor bounds.");
    }
  }

  #reused(priorOutcome: Settlement["outcome"]): never {
    throw new ConvexError({
      code: "EMBEDDED_MUTATION_ID_REUSE",
      message: "Mutation ID was reused for a different logical mutation or replay attempt.",
      priorOutcome,
    });
  }

  /**
   * A replay of an applied mutation answers with the settlement it already has, re-addressed to
   * the rows the replay names, but only when the replay carries the same effects it settled.
   */
  #duplicate(prior: Settlement, request: Request): never {
    let settlement = prior;
    if (request.kind === "apply" && prior.outcome === "applied") {
      const acknowledgements = prior.merge;
      const same = acknowledgements.every((acknowledgement, index) => {
        const effect = request.merge[index];
        return (
          effect !== undefined &&
          acknowledgement.table === effect.table &&
          acknowledgement.field === effect.field &&
          acknowledgement.kind === effect.kind &&
          acknowledgement.effectId === effect.effectId &&
          acknowledgement.hash === effect.hash
        );
      });
      if (acknowledgements.length === request.merge.length && same) {
        settlement = {
          ...prior,
          merge: acknowledgements.map((acknowledgement, index) => ({
            ...acknowledgement,
            rowId: request.merge[index]?.rowId ?? acknowledgement.rowId,
          })),
        };
      }
    }
    throw new ConvexError({
      code: "EMBEDDED_DUPLICATE",
      message: "Mutation was already applied.",
      settlement,
    });
  }

  async #write(
    effect: MergeEffect,
    ordinal: number,
    settlement: Request["settlement"],
    targets: readonly Target[],
    found: Field | null,
  ): Promise<{ fold: boolean; field: Field }> {
    if (
      effect.effectId.length === 0 ||
      effect.payload.byteLength === 0 ||
      effect.payload.byteLength > MAX_MERGE_PAYLOAD_BYTES
    ) {
      throw new Error(`merge payload must contain 1-${MAX_MERGE_PAYLOAD_BYTES} bytes.`);
    }
    if (effect.hash !== (await bytesHash(effect.payload))) {
      throw new Error("merge effect hash does not match its causal bytes.");
    }
    if (
      !/^[0-9a-f]{32}$/.test(effect.actorId) ||
      effect.actorId === "00000000000000000000000000000000"
    ) {
      throw new Error("merge actor ID must be a nonzero lowercase 32-hex string.");
    }
    const { intent } = effect;
    if (intent.op === "initialize" && effect.actorId !== SEED_ACTOR) {
      throw new Error("merge initialization must use the reserved seed actor.");
    }
    if (found && (found.kind !== effect.kind || found.detached)) {
      throw new Error("merge field kind or epoch does not match the active field.");
    }
    const field =
      found ??
      (await this.#fields.create(
        effect,
        effect.kind,
        (await this.#lineage.read(effect))?.epoch ?? 0,
      ));
    // The lineage, the prior effect, and the placement are independent reads of one field. A
    // replayed effect is settled from `prior` alone: its placement against a clock that already
    // holds it is not consulted, so that outcome is held, not thrown.
    const [, prior, placement] = await Promise.all([
      this.#lineage.ensure(effect, field.epoch, settlement),
      this.#effects.read(field, effect.effectId),
      this.#place(field, effect, targets).then(
        (groups) => ({ groups }),
        (error: unknown) => ({ error }),
      ),
    ]);
    if (prior) {
      if (
        prior.state !== "applied" ||
        prior.appendCursor === undefined ||
        prior.rowId !== effect.rowId ||
        !Effects.same(prior, effect)
      ) {
        throw new Error("merge effect ID was reused with different causal bytes.");
      }
      return { fold: false, field };
    }
    if (!("groups" in placement)) throw placement.error;
    await this.#effects.write(field, effect, ordinal);
    await new Clock(this.ctx, field).append(effect.effectId, placement.groups);
    return {
      fold: placement.groups.some((group) => group.height % FOLD_EVERY_HEIGHT === 0n),
      field,
    };
  }

  /**
   * Place an effect's groups on the field's clock.
   *
   * A structural update — one the application authorized by digest — is proven by its context
   * alone: the frames decode canonically, name the declared actor and epoch, and stand on groups
   * this field applied, read one row each. The engine is not consulted and no history is read;
   * whether the operations themselves apply is the merge's deterministic refusal on every replica,
   * the deployment's fold included. An intent-derived group is re-derived against the field's
   * state, which is the one path that still imports the causal base.
   */
  async #place(
    field: Field,
    effect: MergeEffect,
    targets: readonly Target[],
  ): Promise<Array<{ groupId: string; height: bigint }>> {
    if (effect.intent.op !== "merge") {
      await this.#verify(field, effect, targets);
      const placed = this.engine.placed();
      if (placed === undefined) {
        throw new Error("merge intent-derived group was admitted without a placement.");
      }
      return [placed];
    }
    if (effect.intent.updateHash !== effect.hash) {
      throw new Error("merge causal bytes do not match the application-authorized intent.");
    }
    if (effect.actorId === SEED_ACTOR) {
      throw new Error("merge structural update cannot be authored by the seed actor.");
    }
    let frames;
    try {
      frames = Update.frames(Update.decode(new Uint8Array(effect.payload)));
    } catch {
      throw new Error("merge causal bytes do not match the application-authorized intent.");
    }
    if (
      frames.length === 0 ||
      frames.some((frame) => frame.group.actorId !== effect.actorId)
    ) {
      throw new Error("merge causal bytes do not match the application-authorized intent.");
    }
    const placement = await new Clock(this.ctx, field).place(frames);
    if (placement.kind === "deferred") throw this.#deferred(targets);
    if (placement.kind === "refused") {
      throw new Error(`merge causal bytes do not stand on this field: ${placement.reason}.`);
    }
    return placement.frames.map(({ groupId, height }) => ({ groupId, height }));
  }

  /** Re-derive an intent's group against the field's state and admit it, or refuse the push. */
  async #verify(field: Field, effect: MergeEffect, targets: readonly Target[]): Promise<void> {
    const sources: ArrayBuffer[] = [];
    const initialize = effect.intent.op === "initialize";
    const checkpoint = await this.#checkpoints.read(field);
    const [chunks, effects] = await Promise.all([
      checkpoint?.blobId ? this.#blobs.chunks(checkpoint.blobId, MAX_SOURCE_CHECKPOINT_CHUNKS) : [],
      this.#effects.tail(field, checkpoint?.throughCursor, MAX_SOURCE_EFFECTS + 1),
    ]);
    if (chunks === undefined)
      throw new Error("merge verification checkpoint exceeds its bounded source.");
    if (chunks.length > 0) sources.push(Blobs.join(chunks));
    const checkpointBytes = sources.reduce((total, source) => total + source.byteLength, 0);
    if (effects.length > MAX_SOURCE_EFFECTS) {
      throw new Error("merge verification history exceeds its bounded source.");
    }
    if (initialize && (checkpoint !== undefined || effects.length !== 0)) {
      throw new Error("merge initialization requires an empty causal base.");
    }
    sources.push(...effects.map((entry) => entry.bytes));
    const bytes = sources.reduce(
      (total, source) => total + source.byteLength,
      effect.payload.byteLength,
    );
    if (bytes > MAX_SOURCE_BYTES) {
      throw new Error("merge verification bytes exceed the bounded source.");
    }
    const engine = this.engine;
    engine.reset();
    sources.forEach((source, index) =>
      index === 0 && checkpointBytes > 0
        ? engine.importCheckpoint(source, this.#checkpoints.clock(checkpoint))
        : engine.import(source),
    );
    const intent = new TextEncoder().encode(
      JSON.stringify({ kind: effect.kind, actorId: effect.actorId, intent: effect.intent }),
    );
    switch (await engine.verify(intent.buffer, effect.payload)) {
      case "admitted":
        return;
      case "refused":
        throw new Error("merge causal bytes do not match the application-authorized intent.");
      case "deferred":
        throw this.#deferred(targets);
    }
  }

  /**
   * The engine one push runs against: one instance, reset before each field's causal base, so
   * a push touching many fields does not pay to stand a new engine up for each.
   */
  private get engine(): FieldEngine {
    return (this.#engine ??= new FieldEngine());
  }

  #deferred(targets: readonly Target[]): ConvexError<Value> {
    // The group stands on an earlier push of its own author that this deployment has not applied.
    // That push is retained at the replica's queue front, so this one is retried behind it.
    return new ConvexError({
      code: "EMBEDDED_REBASE",
      message: "A merge group stands on causal history the deployment has not applied yet.",
      targets: targets.map(({ table, rowId }) => ({ table, rowId })),
    });
  }

  async #files(files: readonly { storageId: string; delta: number }[]): Promise<void> {
    const seen = new Set<string>();
    for (const file of files) {
      if (file.storageId.length === 0 || !Number.isSafeInteger(file.delta) || file.delta === 0) {
        throw new Error("File changes require a storage ID and a non-zero safe-integer delta.");
      }
      if (seen.has(file.storageId)) {
        throw new Error("File changes must contain at most one delta per storage ID.");
      }
      seen.add(file.storageId);
    }
    for (const file of files) {
      const current = await this.ctx.db
        .query("files")
        .withIndex("by_storageid", (q) => q.eq("storageId", file.storageId))
        .unique();
      const references = (current?.references ?? 0) + file.delta;
      if (!Number.isSafeInteger(references) || references < 0) {
        throw new Error("File reference accounting would become negative or exceed safe bounds.");
      }
      if (current) {
        await this.ctx.db.patch("files", current._id, {
          references,
          version: current.version + 1,
          updatedAt: readTime(),
        });
      } else {
        await this.ctx.db.insert("files", {
          storageId: file.storageId,
          references,
          version: 1,
          updatedAt: readTime(),
        });
      }
    }
  }

  /** Retain the rows a failed mutation displaced, one revision group per commit. */
  async #revisions(
    settlement: { outcome: Settlement["outcome"] },
    revisions: readonly (
      | { content: "value"; table: string; rowId: string; value: unknown }
      | { content: "deleted"; table: string; rowId: string }
    )[],
  ): Promise<Array<{ table: string; rowId: string; revId: string }>> {
    if (revisions.length === 0) return [];
    if (settlement.outcome !== "conflict" && settlement.outcome !== "rejected") {
      throw new Error("Only conflict or rejection settlements may retain revisions.");
    }
    const groupId = crypto.randomUUID();
    const retained: Array<{ table: string; rowId: string; revId: string }> = [];
    const store = new Revisions(this.ctx);
    for (const revision of revisions) {
      const { revId } = await store.create({
        table: revision.table,
        rowId: revision.rowId,
        ...(revision.content === "value" ? { value: revision.value } : {}),
        deleted: revision.content === "deleted",
        origin: settlement.outcome,
        idempotent: true,
        groupId,
        snapshots: [],
      });
      retained.push({ table: revision.table, rowId: revision.rowId, revId });
    }
    return retained;
  }
}
