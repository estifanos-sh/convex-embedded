import { ConvexError, asObjectValidator, v } from "convex/values";
import { EmbeddedDefinitionError, hostedError, redacted } from "../lib/error";
import type { GenericId, GenericValidator, PropertyValidators } from "convex/values";
import type {
  FunctionVisibility,
  GenericDataModel,
  GenericMutationCtx,
  MutationBuilder,
  RegisteredMutation,
} from "convex/server";

import { ReplicaId } from "../component/ledger";
import { settlementValidator } from "../component/model";
import { currentRuntime } from "../contract/wire";
import { withEntropy } from "../lib/entropy";
import { Capture, wireChange } from "./capture";
import { EffectCursor } from "./effect";
import { Edits } from "./edits";
import type { Installation } from "./installation";
import { assertReplicated, replicatedRunQuery } from "./query";
import {
  REPLAY_FIELD,
  matchInserts,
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
import { mergeWitnesses } from "./witness";
import { Mirror } from "./mirror";
import { Budget } from "./budget";
import { identityKeyOf } from "../merge/identity";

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
  const { component, placements, manifest } = installation;
  // The overload typed the handler's context by the application's data model; the projected
  // context built here is dynamic, so the handler takes it as the generic one.
  const handler = definition.handler as MutationHandler;
  const args = asObjectValidator(definition.args ?? {});
  if (args.kind !== "object") {
    throw new EmbeddedDefinitionError("Embedded mutation arguments must be an object validator.");
  }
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
      const [metadata, identity, requestMetadata, identityKey] =
        replay === undefined
          ? [await ctx.meta.getFunctionMetadata(), null, undefined, undefined]
          : await Promise.all([
              ctx.meta.getFunctionMetadata(),
              identityAttribute(ctx),
              ctx.meta.getRequestMetadata(),
              ctx.auth.getUserIdentity().then(identityKeyOf),
            ]);
      const functionName = metadata.name;
      if (
        metadata.visibility !== "public" ||
        replay === undefined ||
        requestMetadata === undefined ||
        identityKey === undefined
      ) {
        const edits = new Edits(ctx, capture, installation);
        // The steps after the handler spend the same transaction's limits as the handler.
        return await (async () => {
          const result = await handler(hostedIntentCtx(ctx, capture, installation), authoredArgs);
          await edits.author();
          await new Mirror(ctx, installation, capture).write(
            [...edits.edited(), ...capture.initializers()],
            capture.inserts().map(({ table, id }) => ({ table, rowId: id })),
          );
          // A direct call has no commit to detach through; the rows it deleted are reported
          // so their fields do not outlive them attached.
          const deleted = await capture.deletedMergeRows();
          if (deleted.length > 0) {
            await ctx.runMutation(component.protocol.detach, { rows: deleted });
          }
          await fan(ctx, installation, capture);
          return result;
        })().catch(async (error: unknown) => {
          throw (await Budget.refusedHosted(ctx.meta, error)) ?? error;
        });
      }
      assertReplicated(manifest, functionName, "mutation");
      if (
        ReplicaId.decode(replay.replicaId) === undefined ||
        ReplicaId.decode(replay.replicaRoot) === undefined
      )
        throw new ConvexError({
          code: "EMBEDDED_INVALID_REPLICA_ID",
          message: "Replica ID must be a nonzero lowercase 32-hex value.",
        });
      assertWireAfterImages(replay.afterImages, placements);
      const runtime = currentRuntime(replay.runtime);
      const { fingerprint, logicalFingerprint, tokenHash } = await replayHashes(
        requestMetadata.requestId,
        functionName,
        authoredArgs,
        replay,
      );
      const witnesses = mergeWitnesses(ctx, installation, replay.reads);
      const mutationId = replay.mutationId;
      const effects = new EffectCursor(ctx, installation, capture, replay.merge);
      await effects.prepare();
      // A replay sent straight to its function runs here in the caller's context and lands
      // only when it applies; one this function cannot settle applied leaves nothing, as a
      // throwing mutation does, and the device settles it through `embedded:push`, which runs it
      // nested so its refusal settles. A replay the ledger holds already, or one sent behind a
      // replay that did not land, is the settle path's too, so the deployment applies replays
      // in the order the device committed them.
      const direct = replay.settle !== true;
      const prepared = await ctx.runQuery(component.replay.prepare, {
        ...(identity === null ? {} : { identity }),
        mutationId,
        replayId: replay.replayId,
        ...(replay.after === undefined ? {} : { after: replay.after }),
        cuts: effects.requests(),
        // The rows the device's run wrote, which the handler reads again here.
        rows: [...rowsOf(replay.afterImages)].flatMap(([table, ids]) =>
          capture.requests(table, ids),
        ),
      });
      capture.held(prepared.rows);
      if (direct && (prepared.settled || prepared.behind)) throw settled();
      effects.held(prepared.cuts);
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
        runQuery: replicatedRunQuery(installation, capture.lineages, (reference, args) =>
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
          delete: (id: GenericId<"_storage">) => deleteFile(ctx, installation, id),
        },
      };
      let result: unknown;
      try {
        result = await withEntropy(replay.mutationTime, replay.randomSeed, () =>
          handler(appCtx, authoredArgs),
        );
      } catch (error) {
        if (replayFailureOf(error, true) !== null) throw error;
        const refusal = await Budget.refused(ctx.meta, error);
        if (refusal !== undefined)
          throw replayFailure("EMBEDDED_INADMISSIBLE", [], refusal, "limitExceeded");
        effects.faulted();
        const { requestId } = await ctx.meta.getRequestMetadata();
        const disclosed = redacted(error, requestId);
        throw replayFailure("EMBEDDED_REJECTED", [], disclosed.message, undefined, disclosed);
      }
      // Past what the push could still settle refused, the run is the settle path's, where the
      // limits it runs under make its refusal typed.
      if (direct && Budget.spent(await ctx.meta.getTransactionMetrics())) throw settled();
      const initial = capture.initializers();
      const inserts = matchInserts(
        replay.mutationId,
        replay.inserts,
        capture.inserts(),
        (local) => effects.seeds(local),
        initial,
      );
      for (const { table, id, localId } of inserts.taken) {
        if (localId !== undefined) capture.lineages.inserted(table, id, localId);
      }
      const seeds = await effects.initializers(initial, inserts);
      const verified = await effects.finish();
      schedules.finish();
      uploads.finish();
      revisions.finish();
      const changes = await capture.changes();
      const changedTargets = changes.map(({ table, rowId }) => ({ table, rowId }));
      const mergeOnlyRows = capture.mergeOnlyRows();
      const authoritative = changes.filter(
        (change) => !mergeOnlyRows.has(`${change.table}\u0000${change.rowId}`),
      );
      const settlement = {
        mutationId,
        outcome: "applied" as const,
        result: result ?? null,
        inserts: inserts.taken.map(({ ordinal, table, id }) => ({ ordinal, table, id })),
        schedules: schedules.list().map((id, ordinal) => ({ ordinal, id })),
        uploads: uploads.list().map((url, ordinal) => ({ ordinal, url })),
        revisions: [...revisions.named()],
      };
      const changed = await capture.changed();
      const minted = new Map(
        inserts.taken.map(({ table, id, localId }) => [`${table}\u0000${id}`, localId]),
      );
      const reached = () => ({
        edited: [...capture.initializers(), ...effects.all()],
        inserted: capture.inserts().map(({ table, id }) => ({
          table,
          rowId: id,
          lineage: minted.get(`${table}\u0000${id}`),
        })),
      });
      const mirror = new Mirror(ctx, installation, capture);
      // The commit writes the copies' first batch in its own call; a row the run made that the
      // deployment seeds after the commit is copied once the seed has landed.
      const seeded = new Set(seeds.map(({ table, rowId }) => `${table}\u0000${rowId}`));
      const { edited, inserted } = reached();
      const requests = (mirror.requests(edited, inserted)[0] ?? []).filter(
        ({ table, rowId }) => !seeded.has(`${table}\u0000${rowId}`),
      );
      const { settlement: committed, mirror: answers } = await ctx
        .runMutation(component.replay.commit, {
          request: {
            kind: "apply",
            identityKey,
            replicaRoot: replay.replicaRoot,
            replicaId: replay.replicaId,
            commitSeq: replay.commitSeq,
            consumedSeq: replay.consumedSeq,
            replayId: replay.replayId,
            fingerprint,
            logicalFingerprint,
            tokenHash,
            runtime,
            ...(identity === null ? {} : { identity }),
            witnesses: witnesses.filter(
              ({ table, rowId, field }) => !effects.carries(table, rowId, field),
            ),
            settlement,
            changes: [
              ...authoritative,
              ...(await untouched(ctx, installation, replay.afterImages, authoritative)),
            ],
            merge: effects.all(),
            lineages: inserts.taken.flatMap(({ ordinal, localId }) =>
              localId === undefined ? [] : [{ ordinal, lineage: localId }],
            ),
            changed,
            copies: requests,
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
      // and throwing here rolls that commit back: a replay whose collaborative reads moved settles
      // as the rebase it is, and only one whose reads held is a group the device forged.
      if (!verified) throw effects.mismatch();
      // A row the run made that no device seed names is the deployment's: it seeds the row as a
      // hosted insert does, once the commit has recorded the lineage the row's fields are keyed by.
      await new Edits(ctx, capture, installation).seed(seeds);
      const after = reached();
      await mirror.write(after.edited, after.inserted, { requests, answers });
      return withCarriedEffectRows(replay.merge, committed);
    },
  });
  return Object.assign(registered, {
    __embeddedHandler: definition.handler,
    __embeddedPlacement: "replicated" as const,
  });
}

/**
 * Each row the device's run wrote that the deployment's run left as it was, as the deployment
 * holds it: the device's optimistic write of it is replaced by what the deployment's run decided.
 * A row the run reached only through a collaborative field left its plain fields as they were,
 * so it is answered too, and the device's optimistic copy settles onto the deployment's row.
 * A row the device inserted has no hosted id and is answered by the replay's own inserts.
 */
async function untouched(
  ctx: GenericMutationCtx<GenericDataModel>,
  installation: Installation,
  afterImages: ReplayRequest["afterImages"],
  changes: ReadonlyArray<{ table: string; rowId: string }>,
): Promise<Array<Awaited<ReturnType<typeof wireChange>>>> {
  const changed = new Set(changes.map(({ table, rowId }) => `${table}\u0000${rowId}`));
  const rows: Array<Awaited<ReturnType<typeof wireChange>>> = [];
  for (const { table, rowId } of afterImages) {
    const key = `${table}\u0000${rowId}`;
    const id = ctx.db.normalizeId(table, rowId);
    if (id === null || changed.has(key)) continue;
    changed.add(key);
    rows.push(await wireChange(installation, table, rowId, await ctx.db.get(table, id)));
  }
  return rows;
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

/** Deletes a file and forgets the upload it was bound to, which lasts as long as the file. */
async function deleteFile(
  ctx: GenericMutationCtx<GenericDataModel>,
  installation: Installation,
  id: GenericId<"_storage">,
): Promise<void> {
  await ctx.storage.delete(id);
  await ctx.runMutation(installation.component.protocol.forget, { storageId: id });
}

function hostedIntentCtx(
  ctx: GenericMutationCtx<GenericDataModel>,
  capture: Capture,
  installation: Installation,
): MutationCtx {
  return {
    ...ctx,
    db: capture,
    storage: {
      generateUploadUrl: () => ctx.storage.generateUploadUrl(),
      getUrl: (id: GenericId<"_storage">) => ctx.storage.getUrl(id),
      getMetadata: (id: GenericId<"_storage">) => ctx.storage.getMetadata(id),
      delete: (id: GenericId<"_storage">) => deleteFile(ctx, installation, id),
    },
    runQuery: replicatedRunQuery(installation, capture.lineages, (reference, args) =>
      ctx.runQuery(reference, args),
    ),
    runMutation: new RevisionCapture(capture, ctx, installation, null).runMutation,
  };
}

/** A replay this call does not settle: its device settles it through `embedded:push`. */
function settled() {
  return hostedError(
    "EMBEDDED_REPLICATION",
    "This replay settles through embedded:push, which runs it nested so a refusal settles.",
  );
}

/** The rows a replay's after-images name, by table. */
function rowsOf(images: ReadonlyArray<{ table: string; rowId: string }>): Map<string, string[]> {
  const rows = new Map<string, Set<string>>();
  for (const { table, rowId } of images) rows.set(table, (rows.get(table) ?? new Set()).add(rowId));
  return new Map([...rows].map(([table, ids]) => [table, [...ids]]));
}
