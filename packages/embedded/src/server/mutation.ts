import { ConvexError, asObjectValidator, v } from "convex/values";
import type { GenericValidator, PropertyValidators } from "convex/values";
import type {
  FunctionVisibility,
  GenericDataModel,
  GenericDatabaseWriter,
  GenericMutationCtx,
  MutationBuilder,
  RegisteredMutation,
} from "convex/server";

import { ReplicaId } from "../component/replica";
import { settlementValidator } from "../component/model";
import { canonicalResult } from "../contract/result";
import { currentRuntime } from "../contract/wire";
import { withEntropy } from "../lib/entropy";
import { hashValue } from "../lib/hash";
import { checkedDisclosure } from "../schema/disclosure";
import { validatorIdReferences, validatorIdValues } from "../schema/id";
import { WriteCapture } from "./capture";
import { EffectCursor } from "./effect";
import { componentPath, referencePath } from "./hosted";
import type { Installation } from "./installation";
import {
  assertReplicatedReference,
  assertReplicatedTarget,
  mutationCall,
  projectComponentQueryResult,
  projectRevision,
  queryCall,
  type QueryMergeDisclosure,
} from "./query";
import {
  REPLAY_FIELD,
  assertExpectedInserts,
  assertWireAfterImages,
  componentFailure,
  embeddedFailure,
  identityAttribute,
  replayFailure,
  replayHashes,
  replayRequestValidator,
  withCarriedEffectRows,
  type ReplayRequest,
} from "./replay";
import type { EmbeddedMutationCtx, MergeIntentWriter } from "./replicated";
import {
  RevisionCapture,
  projectRevisionExpectation,
  revisionArgs,
  revisionExpectation,
} from "./revision";
import { ScheduleCapture } from "./schedule";
import { UploadCapture } from "./storage";
import { inspectWitnesses } from "./witness";

/**
 * A replicated mutation as its builder's implementation receives it: the typed overload has
 * already checked the handler against the definition's validators, so only its presence matters.
 */
export type MutationDefinition<Ctx> = {
  args?: PropertyValidators | GenericValidator;
  returns?: PropertyValidators | GenericValidator;
  merge?: QueryMergeDisclosure;
  handler: (ctx: Ctx, ...args: never[]) => unknown;
};

type MutationHandler = (
  ctx: EmbeddedMutationCtx<GenericDataModel>,
  args: Record<string, unknown>,
) => unknown;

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
    throw new Error("Embedded mutation arguments must be an object validator.");
  }
  const disclosure = checkedDisclosure(definition.merge, mergeFields);
  if (Object.hasOwn(args.fields, REPLAY_FIELD)) {
    throw new Error(`Embedded mutation argument ${REPLAY_FIELD} is reserved.`);
  }
  const registered = base({
    args: args.extend({ [REPLAY_FIELD]: v.optional(replayRequestValidator) }),
    returns: mutationReturnsValidator(definition.returns),
    handler: async (
      ctx: GenericMutationCtx<GenericDataModel>,
      {
        [REPLAY_FIELD]: replay,
        ...authoredArgs
      }: Record<string, unknown> & { [REPLAY_FIELD]?: ReplayRequest },
    ) => {
      const capture = new WriteCapture(
        ctx.db,
        installation,
        async (rows) => await ctx.runQuery(component.protocol.materialize, { rows }),
        disclosure,
      );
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
        const result = await handler(hostedIntentCtx(ctx, capture.db, installation), authoredArgs);
        // A direct call has no commit to detach through; the rows it deleted are reported
        // so their fields do not outlive them attached.
        const deleted = await capture.deletedMergeRows();
        if (deleted.length > 0) {
          await ctx.runMutation(component.protocol.detach, { rows: deleted });
        }
        return result;
      }
      if (ReplicaId.decode(replay.replicaId) === undefined) {
        throw new Error("Replica ID must be a nonzero lowercase 32-hex value.");
      }
      assertReplicatedTarget(manifest, functionName, "mutation");
      assertWireAfterImages(replay.afterImages, placements);
      const runtime = currentRuntime(replay.runtime);
      const { fingerprint, logicalFingerprint, tokenHash } = await replayHashes(
        requestMetadata.requestId,
        functionName,
        authoredArgs,
        replay,
      );
      const witnessState = await inspectWitnesses(
        ctx,
        capture,
        installation,
        replay.reads,
        disclosure,
      );
      const mutationId = replay.mutationId;
      const effects = new EffectCursor(capture, replay.merge, mergeFields);
      const schedules = new ScheduleCapture(ctx.scheduler, mutationId, replay.schedules);
      const uploads = new UploadCapture(ctx.storage, mutationId, replay.uploads);
      const db = effects.writer();
      const revisions = new RevisionCapture(
        capture,
        ctx.runMutation.bind(ctx),
        ctx.runQuery.bind(ctx),
        installation,
        replay,
      );
      const appCtx: EmbeddedMutationCtx<GenericDataModel> = {
        ...ctx,
        db,
        runQuery: replicatedMutationQuery(ctx, installation),
        runMutation: revisions.runMutation,
        scheduler: schedules.writer(),
        storage: uploads.writer(),
      };
      let result: unknown;
      try {
        result = await withEntropy(replay.mutationTime, replay.randomSeed, () =>
          handler(appCtx, authoredArgs),
        );
      } catch (error) {
        if (embeddedFailure(error) !== null) throw error;
        throw replayFailure(
          "EMBEDDED_REJECTED",
          [],
          error instanceof Error ? error.message : String(error),
        );
      }
      await effects.initializers(capture.initializers());
      effects.finish();
      schedules.finish();
      uploads.finish();
      await revisions.finish();
      const changes = await capture.changes();
      const changedTargets = changes.map(({ table, rowId }) => ({ table, rowId }));
      const mergeOnlyRows = capture.mergeOnlyRows();
      const authoritative = changes.filter(
        (change) => !mergeOnlyRows.has(`${change.table}\u0000${change.rowId}`),
      );
      if (replay) {
        const canonical = canonicalResult(
          result ?? null,
          mutationId,
          capture.inserts(),
          schedules.ids(),
          uploads.urls(),
          validatorIdReferences(definition.returns, result),
          {},
          new Map(Array.from(mergeFields, ([table, fields]) => [table, new Set(fields.keys())])),
          validatorIdValues(definition.args, authoredArgs),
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
        schedules: schedules.settled(),
        uploads: uploads.settled(),
        revisions: [],
      };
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
              : witnessState.conflict
                ? {
                    kind: "conflict",
                    targets: changedTargets,
                    ...(witnessState.reason === undefined ? {} : { reason: witnessState.reason }),
                  }
                : {
                    kind: "ready",
                    witnesses: witnessState.merge.filter(
                      ({ table, rowId }) => !revisions.hasRestore(table, rowId),
                    ),
                  },
            settlement,
            changes: authoritative,
            merge: effects.all(),
            files: await capture.files(),
          },
        })
        .catch(async (error: unknown) => {
          const failure = componentFailure(error);
          if (!failure) throw error;
          throw replayFailure(failure.code, failure.targets, failure.reason);
        });
      return withCarriedEffectRows(replay.merge, committed);
    },
  });
  return Object.assign(registered, {
    __embeddedHandler: definition.handler,
    __embeddedPlacement: "replicated" as const,
    __embeddedMergeDisclosure: disclosure,
  });
}

function mutationReturnsValidator(
  returns: PropertyValidators | GenericValidator | undefined,
): GenericValidator | undefined {
  if (returns === undefined) return undefined;
  return v.union(asObjectValidator(returns), settlementValidator);
}

function hostedIntentCtx(
  ctx: GenericMutationCtx<GenericDataModel>,
  projectedDb: GenericDatabaseWriter<GenericDataModel>,
  installation: Installation,
): EmbeddedMutationCtx<GenericDataModel> {
  const reject = (): never => {
    throw new ConvexError({
      code: "EMBEDDED_UNSUPPORTED",
      message:
        "A direct hosted call to a mutation that executes a merge intent method fails unless it carries an Embedded-generated effect.",
    });
  };
  const db: GenericDatabaseWriter<GenericDataModel> & MergeIntentWriter = Object.assign(
    projectedDb,
    {
      count: { add: reject },
      field: { merge: reject },
      set: { add: reject, delete: reject },
      text: { splice: reject },
    },
  );
  return {
    ...ctx,
    db,
    runQuery: replicatedMutationQuery(ctx, installation),
    runMutation: replicatedMutationCall(ctx, installation),
  };
}

function replicatedMutationQuery(
  ctx: GenericMutationCtx<GenericDataModel>,
  { tableNames, placements, manifest }: Installation,
): GenericMutationCtx<GenericDataModel>["runQuery"] {
  return queryCall(async (reference, args) => {
    const component = componentPath(reference);
    if (component !== undefined) {
      return projectComponentQueryResult(
        placements,
        tableNames,
        component,
        await ctx.runQuery(reference, args),
      );
    }
    assertReplicatedReference(manifest, reference, "query");
    return await ctx.runQuery(reference, args);
  });
}

function replicatedMutationCall(
  ctx: GenericMutationCtx<GenericDataModel>,
  { tableNames, placements, manifest }: Installation,
): GenericMutationCtx<GenericDataModel>["runMutation"] {
  return mutationCall(async (reference, args) => {
    if (componentPath(reference) === undefined) {
      assertReplicatedReference(manifest, reference, "mutation");
      throw new Error(
        "Embedded replicated mutations cannot call nested app mutations until their writes can join the parent replay capture.",
      );
    }
    const path = referencePath(reference);
    let componentArgs = args;
    if (path?.endsWith("/rev/create") || path?.endsWith("/rev/retain")) {
      const revision = projectRevisionExpectation(
        placements,
        tableNames,
        revisionExpectation(args),
      );
      componentArgs = revisionArgs(args, revision);
    }
    const result = await ctx.runMutation(reference, componentArgs);
    return path?.endsWith("/rev/create") ||
      path?.endsWith("/rev/retain") ||
      path?.endsWith("/rev/restore")
      ? projectRevision(placements, tableNames, result)
      : result;
  });
}
