import { asObjectValidator, v } from "convex/values";
import { EmbeddedDefinitionError } from "../lib/error";
import type { GenericId, GenericValidator, PropertyValidators } from "convex/values";
import type {
  FunctionVisibility,
  GenericDataModel,
  GenericMutationCtx,
  MutationBuilder,
  RegisteredMutation,
} from "convex/server";

import { settlementValidator } from "../component/model";
import { canonicalResult } from "../contract/result";
import { currentRuntime } from "../contract/wire";
import { withEntropy } from "../lib/entropy";
import { hashValue } from "../lib/hash";
import { validatorIdReferences, validatorIdValues } from "../schema/id";
import { validatorJson } from "../schema/meta";
import { Capture } from "./capture";
import { EffectCursor } from "./effect";
import { Edits } from "./edits";
import type { Installation } from "./installation";
import { assertReplicated, replicatedRunQuery } from "./query";
import {
  REPLAY_FIELD,
  assertExpectedInserts,
  assertWireAfterImages,
  replayFailureOf,
  identityAttribute,
  replayFailure,
  replayHashes,
  replayRequestValidator,
  withCarriedEffectRows,
  type ReplayRequest,
} from "./replay";
import type { MutationCtx } from "./replicated";
import { RevisionCapture } from "./revision";
import { Allocations } from "./allocation";
import { inspectWitnesses } from "./witness";
import { Mirror } from "./mirror";

/**
 * A replicated mutation as its builder's implementation receives it: the typed overload has
 * already checked the handler against the definition's validators, so only its presence matters.
 */
export type MutationDefinition<Ctx> = {
  args?: PropertyValidators | GenericValidator | void;
  returns?: PropertyValidators | GenericValidator | void;
  handler: (ctx: Ctx, ...args: never) => unknown;
};

type MutationHandler = (ctx: MutationCtx, args: Record<string, unknown>) => unknown;

/** Registers one replicated mutation: the hosted function that replays a client's local run. */
export function replicatedMutation<Visibility extends FunctionVisibility, Ctx>(
  base: MutationBuilder<GenericDataModel, Visibility>,
  installation: Installation,
  definition: MutationDefinition<Ctx>,
): RegisteredMutation<Visibility, never, unknown> {
  const { component, mergeFields, placements, manifest } = installation;
  // The overload typed the handler's context by the application's data model; the projected
  // context built here is dynamic, so the handler takes it as the generic one.
  const handler = definition.handler as MutationHandler;
  const args = asObjectValidator(definition.args ?? {});
  if (args.kind !== "object") {
    throw new EmbeddedDefinitionError("Embedded mutation arguments must be an object validator.");
  }
  const returnsJson =
    definition.returns === undefined
      ? undefined
      : validatorJson(asObjectValidator(definition.returns));
  if (Object.hasOwn(args.fields, REPLAY_FIELD)) {
    throw new EmbeddedDefinitionError(`Embedded mutation argument ${REPLAY_FIELD} is reserved.`);
  }
  const registered = base({
    args: args.extend({ [REPLAY_FIELD]: replayRequestValidator.optional() }),
    ...(definition.returns === undefined
      ? {}
      : { returns: v.union(asObjectValidator(definition.returns), settlementValidator) }),
    handler: async (
      ctx: GenericMutationCtx<GenericDataModel>,
      {
        [REPLAY_FIELD]: replay,
        ...authoredArgs
      }: Record<string, unknown> & { [REPLAY_FIELD]?: ReplayRequest },
    ) => {
      const capture = new Capture(ctx, installation, undefined, ctx.db);
      // Each of these is a round trip to the host; a replay needs all three, so they travel
      // together.
      const [metadata, identity, requestMetadata] =
        replay === undefined
          ? [await ctx.meta.getFunctionMetadata(), null, undefined]
          : await Promise.all([
              ctx.meta.getFunctionMetadata(),
              identityAttribute(ctx),
              ctx.meta.getRequestMetadata(),
            ]);
      const functionName = metadata.name;
      if (
        metadata.visibility !== "public" ||
        replay === undefined ||
        requestMetadata === undefined
      ) {
        capture.rejectHostedMerge();
        const edits = new Edits(ctx, capture, installation);
        const result = await handler(hostedIntentCtx(ctx, capture, installation), authoredArgs);
        await edits.author();
        await new Mirror(ctx, installation).write([...edits.edited(), ...capture.initializers()]);
        // A direct call has no commit to detach through; the rows it deleted are reported
        // so their fields do not outlive them attached.
        const deleted = await capture.deletedMergeRows();
        if (deleted.length > 0) {
          await ctx.runMutation(component.protocol.detach, { rows: deleted });
        }
        await fan(ctx, installation, capture);
        return result;
      }
      assertReplicated(manifest, functionName, "mutation");
      assertWireAfterImages(replay.afterImages, placements);
      const runtime = currentRuntime(replay.runtime);
      const { fingerprint, logicalFingerprint, tokenHash } = await replayHashes(
        requestMetadata.requestId,
        functionName,
        authoredArgs,
        replay,
      );
      const witnessState = await inspectWitnesses(ctx, capture, installation, replay.reads);
      const mutationId = replay.mutationId;
      const effects = new EffectCursor(ctx, installation, capture, replay.merge);
      await effects.prepare();
      const schedules = new Allocations(
        mutationId,
        replay.schedules,
        "EMBEDDED_SCHEDULE_EFFECT",
        "Mutation produced missing, reordered, or unexpected scheduled functions.",
      );
      const uploads = new Allocations(
        mutationId,
        replay.uploads,
        "EMBEDDED_UPLOAD_EFFECT",
        "Mutation produced missing, reordered, or unexpected upload URLs.",
      );
      const revisions = new RevisionCapture(capture, ctx, installation, replay);
      const appCtx: MutationCtx = {
        ...ctx,
        db: capture,
        runQuery: replicatedRunQuery(installation, (reference, args) =>
          ctx.runQuery(reference, args),
        ),
        runMutation: revisions.runMutation,
        scheduler: {
          runAfter: (delay, reference, ...args) =>
            schedules.noted(ctx.scheduler.runAfter(delay, reference, ...args)),
          runAt: (at, reference, ...args) =>
            schedules.noted(ctx.scheduler.runAt(at, reference, ...args)),
          cancel: (id) => ctx.scheduler.cancel(id),
        },
        storage: {
          generateUploadUrl: () => uploads.noted(ctx.storage.generateUploadUrl()),
          getUrl: (id: GenericId<"_storage">) => ctx.storage.getUrl(id),
          getMetadata: (id: GenericId<"_storage">) => ctx.storage.getMetadata(id),
          delete: (id: GenericId<"_storage">) => ctx.storage.delete(id),
        },
      };
      let result: unknown;
      try {
        result = await withEntropy(replay.mutationTime, replay.randomSeed, () =>
          handler(appCtx, authoredArgs),
        );
      } catch (error) {
        if (replayFailureOf(error, true) !== null) throw error;
        effects.faulted();
        throw replayFailure(
          "EMBEDDED_REJECTED",
          [],
          error instanceof Error ? error.message : String(error),
        );
      }
      for (const insert of capture.inserts()) {
        const lineage = replay.inserts[insert.ordinal]?.localId;
        if (lineage !== undefined) capture.lineages.inserted(insert.table, insert.id, lineage);
      }
      // The carried effects are judged after the replay's own reads: a run whose reads moved can
      // author inserts and edits the device's never did, and settles as the conflict it is.
      const verified = await effects
        .initializers(capture.initializers())
        .then(async () => await effects.finish())
        .catch(async (error: unknown) => {
          if (!witnessState.conflict || replayFailureOf(error, true) !== null) throw error;
          // A row only this run inserted is rolled back with it: the deployment never holds it,
          // and no device row answers its id.
          const inserted = new Set(capture.inserts().map(({ id }) => id));
          const targets = (await capture.changes())
            .filter(({ rowId }) => !inserted.has(rowId))
            .map(({ table, rowId }) => ({ table, rowId }));
          throw replayFailure("EMBEDDED_CONFLICT", targets, witnessState.reason);
        });
      schedules.finish();
      uploads.finish();
      await revisions.finish();
      const changes = await capture.changes();
      const changedTargets = changes.map(({ table, rowId }) => ({ table, rowId }));
      const mergeOnlyRows = capture.mergeOnlyRows();
      const authoritative = changes.filter(
        (change) => !mergeOnlyRows.has(`${change.table}\u0000${change.rowId}`),
      );
      // A plain read that moved is a conflict when the mutation wrote plain state from it: the
      // device's row has to be re-rooted on what the deployment holds. A mutation that wrote only
      // collaborative effects — a keystroke whose authorization read the row while another device
      // retitled it — re-ran here against the current row and wrote nothing plain, so there is
      // nothing to re-root and its effects stand.
      const plainConflict = witnessState.conflict && authoritative.length > 0;
      if (replay) {
        const canonical = canonicalResult(
          result ?? null,
          mutationId,
          capture.inserts(),
          schedules.list(),
          uploads.list(),
          validatorIdReferences(returnsJson, result),
          {},
          new Map(Array.from(mergeFields, ([table, fields]) => [table, new Set(fields.keys())])),
          validatorIdValues(validatorJson(args), authoredArgs),
        );
        const authoritativeResultHash = await hashValue(canonical);
        if (authoritativeResultHash !== replay.resultHash) {
          throw replayFailure(
            witnessState.conflict ? "EMBEDDED_CONFLICT" : "EMBEDDED_DIVERGENCE",
            changes,
            witnessState.reason,
          );
        }
      }
      assertExpectedInserts(replay.mutationId, replay.inserts, capture.inserts());
      const settlement = {
        mutationId,
        outcome: "applied" as const,
        result: result ?? null,
        inserts: capture.inserts(),
        schedules: schedules.list().map((id, ordinal) => ({ ordinal, id })),
        uploads: uploads.list().map((url, ordinal) => ({ ordinal, url })),
        revisions: [],
      };
      await fan(ctx, installation, capture);
      const committed = await ctx
        .runMutation(component.protocol.commit, {
          request: {
            kind: "apply",
            replicaId: replay.replicaId,
            commitSeq: replay.commitSeq,
            consumedSeq: replay.consumedSeq,
            replayId: replay.replayId,
            fingerprint,
            logicalFingerprint,
            tokenHash,
            runtime,
            ...(identity === null ? {} : { identity }),
            verification: witnessState.unsupported
              ? { kind: "unsupported" }
              : plainConflict
                ? {
                    kind: "conflict",
                    targets: changedTargets,
                    ...(witnessState.reason === undefined ? {} : { reason: witnessState.reason }),
                  }
                : {
                    kind: "ready",
                    witnesses: witnessState.merge.filter(
                      ({ table, rowId, field }) =>
                        !revisions.hasRestore(table, rowId) &&
                        !effects.carries(table, rowId, field),
                    ),
                  },
            settlement,
            changes: authoritative,
            merge: effects.all(),
            lineages: replay.inserts.flatMap(({ ordinal, localId }) =>
              localId === undefined ? [] : [{ ordinal, lineage: localId }],
            ),
          },
        })
        .catch(async (error: unknown) => {
          const failure = replayFailureOf(error, false);
          if (!failure) throw error;
          throw replayFailure(
            failure.code,
            failure.targets.length > 0 ? failure.targets : changedTargets,
            failure.reason,
            failure.refusal,
          );
        });
      // A group the handler's verbs no longer author is judged after the commit's own witnesses,
      // and throwing here rolls that commit back: a replay whose reads moved settles as the
      // conflict or rebase they are, and only one whose reads held is a group the device forged.
      if (!verified) {
        if (witnessState.conflict)
          throw replayFailure("EMBEDDED_CONFLICT", changedTargets, witnessState.reason);
        throw effects.mismatch();
      }
      await new Mirror(ctx, installation).write([...capture.initializers(), ...effects.all()]);
      return withCarriedEffectRows(replay.merge, committed);
    },
  });
  return Object.assign(registered, {
    __embeddedHandler: definition.handler,
    __embeddedPlacement: "replicated" as const,
  });
}

/** Hands the rows the mutation wrote to the fan, which finds the pages they reach. */
async function fan(
  ctx: GenericMutationCtx<GenericDataModel>,
  installation: Installation,
  capture: Capture,
): Promise<void> {
  const rows = await capture.changed();
  if (rows.length > 0) await ctx.runMutation(installation.component.rows.changed, { rows });
}

function hostedIntentCtx(
  ctx: GenericMutationCtx<GenericDataModel>,
  capture: Capture,
  installation: Installation,
): MutationCtx {
  return {
    ...ctx,
    db: capture,
    runQuery: replicatedRunQuery(installation, (reference, args) => ctx.runQuery(reference, args)),
    runMutation: new RevisionCapture(capture, ctx, installation, null).runMutation,
  };
}
