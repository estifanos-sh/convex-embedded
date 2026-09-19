import { assertReplicaId } from "../component/settlement";
import type { ComponentApi } from "../component/_generated/component";
import type {
  ActionBuilder,
  ArgsArrayForOptionalValidator,
  ArgsArrayToObject,
  DefaultArgsForOptionalValidator,
  GenericDataModel,
  GenericDatabaseWriter,
  GenericActionCtx,
  GenericMutationCtx,
  GenericQueryCtx,
  FunctionReference,
  MutationBuilder,
  QueryBuilder,
  RegisteredAction,
  RegisteredMutation,
  RegisteredQuery,
  ReturnValueForOptionalValidator,
  Scheduler,
} from "convex/server";
import {
  actionGeneric,
  internalActionGeneric,
  internalMutationGeneric,
  internalQueryGeneric,
  makeFunctionReference,
  mutationGeneric,
  queryGeneric,
} from "convex/server";
import { asObjectValidator, ConvexError, v } from "convex/values";
import type {
  GenericValidator,
  Infer,
  PropertyValidators,
  Validator,
  VObject,
} from "convex/values";

import {
  assertFiniteDelta,
  assertIntentField,
  assertTextBase,
  emptyCrdtValue,
  fieldValue,
  textSpliceIntent,
  validateCountAdd,
  validateSetField,
  validateTextSplice,
  withEmptyCrdtValues,
} from "../schema/field";
import { bytesHash, canonicalJson, hashDocument, hashValue } from "../lib/hash";
import { validatorIdReferences, validatorIdValues } from "../schema/id";
import { disclosedFields, guardDisclosure, normalizeDisclosure } from "../schema/disclosure";
import {
  EMBEDDED_PROTOCOL_MISMATCH,
  CURRENT_WIRE_CONTRACT_ID,
  isWireContractId,
  selectWireContractId,
  type WireContractId,
} from "../contract/wire";
import { withEntropy } from "../lib/entropy";
import {
  authoritativeChange,
  crdtCheckpointManifestValidator,
  crdtEffectValidator,
  insertRefValidator,
  pointReadWitnessValidator,
  readBoundValidator,
  pullChangeValidator,
  pullCrdtValidator,
  resultRowValidator,
  revisionCheckpointValidator,
  settlementFields,
} from "../component/model";
import {
  analyzeEmbeddedSchema,
  embeddedSchemaMeta,
  fieldPlacements,
  projectWireDoc,
  assertReplicatedTable,
  assertReplicatedIndex,
  type ConvexEmbeddedSchema,
  type EmbeddedSchemaDefinition,
  type EmbeddedSchemaPlacements,
  type ReplicatedDataModel,
  type ServerDataModel,
} from "../schema/define";
import { normalizeMutationResult } from "../contract/result";
import {
  assertReplicatedReference,
  assertReplicatedTarget,
  buildQueryBuilder,
  completeQueryRows,
  replicatedCrdtRow,
  schemaCrdtFields,
  invokeQueryCapture,
  isEmbeddedComponentReference,
  projectComponentQueryResult,
  projectRevision,
  type FunctionManifest,
  type QueryCrdtDisclosure,
} from "./query";
import {
  compileStorageIdPaths,
  diffStorageIds,
  readStorageIds,
  type CompiledStorageIdPaths,
} from "../storage/id";

const MAX_TRACKED_ROWS = 1_024;
const MAX_TRACKED_RANGES = 1_024;
const MAX_TRACKED_SCAN = 8_192;
const MAX_CRDT_WITNESSES = 8_192;
/** The argument a replicated mutation's replay envelope travels under; reserved from applications. */
const REPLAY_FIELD = "embeddedReplay";
const SEED_ACTOR = "73656564000000000000000000000001";

type EmbeddedRegisteredFunction = {
  __embeddedHandler?: (ctx: unknown, args: Record<string, unknown>) => unknown;
  __embeddedPlacement?: "replicated" | "remote";
  __embeddedCrdtDisclosure?: QueryCrdtDisclosure;
};

type EmbeddedComponent = ComponentApi<string | undefined>;
type CrdtKind = "text" | "count" | "doc" | "set";

type CrdtEffect = Infer<typeof crdtEffectValidator>;

type RevisionCheckpoint = {
  ordinal: number;
  operation: "create" | "retain";
  table: string;
  rowId: string;
  snapshots: Array<{
    field: string;
    kind: CrdtKind;
    bytes: ArrayBuffer;
    hash: string;
  }>;
};

type ReplayEnvelope = {
  replicaId: string;
  commitSeq: bigint;
  consumedSeq: bigint;
  mutationId: string;
  replayId: string;
  fingerprint: string;
  logicalFingerprint: string;
  tokenHash: string;
  runtime: { schemaHash: string; moduleGraphHash: string; contractId: string };
  resultHash: string;
  mutationTime: number;
  randomSeed: string;
  reads: ReadWitness[];
  inserts: InsertRef[];
  schedules: ScheduleRef[];
  uploads: UploadRef[];
  crdt: CrdtEffect[];
  revisionCheckpoints: RevisionCheckpoint[];
};

type RevisionCandidate =
  | { content: "value"; table: string; rowId: string; value: unknown }
  | { content: "deleted"; table: string; rowId: string };

type InsertRef = { mutationId: string; ordinal: number; table: string };
type ScheduleRef = { mutationId: string; ordinal: number };
type UploadRef = { mutationId: string; ordinal: number };
type MutationStorage = GenericMutationCtx<any>["storage"];

type ReadWitness =
  | {
      kind: "point";
      table: string;
      rowId: string;
      plainHash: string;
      crdt: Array<{
        field: string;
        epoch: number;
        cursor?: string;
      }>;
    }
  | {
      kind: "range";
      table: string;
      index: string;
      equality: Array<{ field: string; value: unknown; commitTs?: true }>;
      limit?: number;
      lower?: { field: string; value: unknown; inclusive: boolean; commitTs?: true };
      upper?: { field: string; value: unknown; inclusive: boolean; commitTs?: true };
      order: "asc" | "desc";
      membersHash: string;
    };

type SettlementBase = {
  mutationId: string;
  inserts: Array<{ ordinal: number; table: string; id: string }>;
  schedules: Array<{ ordinal: number; id: string }>;
  uploads: Array<{ ordinal: number; url: string }>;
  revisions: Array<{ table: string; rowId: string; revId: string }>;
};

type ConflictSettlementError = { code: "EMBEDDED_CONFLICT"; reason?: string };
type RejectedSettlementError = {
  code: "EMBEDDED_REJECTED" | "EMBEDDED_DIVERGENCE";
  /** Bounded diagnostic text; the durable disposition is the code alone. */
  reason?: string;
};

const REJECTION_REASON_MAX = 512;
type RebaseSettlementError = { code: "EMBEDDED_REBASE" };

type SettlementInput = SettlementBase &
  (
    | { outcome: "applied"; result: unknown }
    | { outcome: "conflict"; error: ConflictSettlementError }
    | { outcome: "rejected"; error: RejectedSettlementError }
    | { outcome: "rebase"; error: RebaseSettlementError }
  );

type FailureSettlementInput = Exclude<SettlementInput, { outcome: "applied" }>;

type Settlement = SettlementInput & {
  crdt: Array<{
    effectId: string;
    table: string;
    rowId: string;
    field: string;
    kind: CrdtKind;
    hash: string;
    cursor: string;
  }>;
  authoritative: Array<
    | {
        op: "put";
        table: string;
        rowId: string;
        fields: unknown;
        plainHash: string;
      }
    | { op: "del"; table: string; rowId: string; plainHash: string }
  >;
};

type WireSettlement = Settlement;

type CrdtIntentWriter = {
  merge: {
    apply(table: string, id: string, field: string, change: { update: ArrayBuffer }): Promise<void>;
  };
  text: {
    splice(
      table: string,
      id: string,
      field: string,
      change: { index: number; delete: number; insert: string; base?: string },
    ): Promise<void>;
  };
  count: {
    add(table: string, id: string, field: string, value: number): Promise<void>;
  };
  set: {
    add(table: string, id: string, field: string, value: unknown): Promise<void>;
    delete(table: string, id: string, field: string, value: unknown): Promise<void>;
  };
};

type EmbeddedMutationCtx<DataModel extends GenericDataModel> = Omit<
  GenericMutationCtx<DataModel>,
  "db"
> & {
  db: GenericDatabaseWriter<DataModel> & CrdtIntentWriter;
};

type EmbeddedQueryBuilder<
  DataModel extends GenericDataModel,
  Visibility extends "public" | "internal",
> = <
  ArgsValidator extends PropertyValidators | void | Validator<any, any, any>,
  ReturnsValidator extends PropertyValidators | GenericValidator | void,
  ReturnValue extends ReturnValueForOptionalValidator<ReturnsValidator> = any,
  OneOrZeroArgs extends ArgsArrayForOptionalValidator<ArgsValidator> =
    DefaultArgsForOptionalValidator<ArgsValidator>,
>(func: {
  args?: ArgsValidator;
  returns?: ReturnsValidator;
  crdt?: QueryCrdtDisclosure;
  handler: (ctx: GenericQueryCtx<DataModel>, ...args: OneOrZeroArgs) => ReturnValue;
}) => RegisteredQuery<Visibility, ArgsArrayToObject<OneOrZeroArgs>, ReturnValue>;

type EmbeddedMutationBuilder<
  DataModel extends GenericDataModel,
  Visibility extends "public" | "internal",
> = (<
  ArgsValidator extends PropertyValidators | void | Validator<any, any, any>,
  ReturnsValidator extends PropertyValidators | GenericValidator | void,
  ReturnValue extends ReturnValueForOptionalValidator<ReturnsValidator> = any,
  OneOrZeroArgs extends ArgsArrayForOptionalValidator<ArgsValidator> =
    DefaultArgsForOptionalValidator<ArgsValidator>,
>(func: {
  args?: ArgsValidator;
  returns?: ReturnsValidator;
  /**
   * The CRDT fields this mutation reads, per table. A field left out is neither materialized on
   * the deployment nor readable by the handler, and its read witness is not verified on push:
   * the handler could not have depended on it. Every declared field still replicates. Omit it to
   * read every declared field.
   */
  crdt?: QueryCrdtDisclosure;
  handler: (ctx: EmbeddedMutationCtx<DataModel>, ...args: OneOrZeroArgs) => ReturnValue;
}) => RegisteredMutation<Visibility, ArgsArrayToObject<OneOrZeroArgs>, ReturnValue>) &
  MutationBuilder<DataModel, Visibility>;

type RemoteMutationBuilder<
  DataModel extends GenericDataModel,
  Visibility extends "public" | "internal",
> = (<
  ArgsValidator extends PropertyValidators | void | Validator<any, any, any>,
  ReturnsValidator extends PropertyValidators | GenericValidator | void,
  ReturnValue extends ReturnValueForOptionalValidator<ReturnsValidator> = any,
  OneOrZeroArgs extends ArgsArrayForOptionalValidator<ArgsValidator> =
    DefaultArgsForOptionalValidator<ArgsValidator>,
>(func: {
  args?: ArgsValidator;
  returns?: ReturnsValidator;
  handler: (ctx: GenericMutationCtx<DataModel>, ...args: OneOrZeroArgs) => ReturnValue;
}) => RegisteredMutation<Visibility, ArgsArrayToObject<OneOrZeroArgs>, ReturnValue>) &
  MutationBuilder<DataModel, Visibility>;

type RemoteActionBuilder<
  DataModel extends GenericDataModel,
  Visibility extends "public" | "internal",
> = (<
  ArgsValidator extends PropertyValidators | void | Validator<any, any, any>,
  ReturnsValidator extends PropertyValidators | GenericValidator | void,
  ReturnValue extends ReturnValueForOptionalValidator<ReturnsValidator> = any,
  OneOrZeroArgs extends ArgsArrayForOptionalValidator<ArgsValidator> =
    DefaultArgsForOptionalValidator<ArgsValidator>,
>(func: {
  args?: ArgsValidator;
  returns?: ReturnsValidator;
  handler: (ctx: GenericActionCtx<DataModel>, ...args: OneOrZeroArgs) => ReturnValue;
}) => RegisteredAction<Visibility, ArgsArrayToObject<OneOrZeroArgs>, ReturnValue>) &
  ActionBuilder<DataModel, Visibility>;

/**
 * Application bindings required to expose an embedded Convex surface.
 *
 * @typeParam Schema The placement-aware schema used by the app.
 * @remarks
 * `manifest` restricts device execution to functions discovered by the bundler.
 */
export type DefineEmbeddedOptions<Schema extends EmbeddedSchemaDefinition> = {
  component: EmbeddedComponent;
  manifest?: FunctionManifest;
  schema: Schema;
};

/**
 * Server builders and transport functions derived from an embedded schema.
 *
 * @typeParam Schema The schema supplied to {@link defineEmbedded}.
 * @remarks
 * Use `replicated` for functions that can execute on a device and `remote` for
 * hosted-only functions.
 */
export type DefinedEmbedded<Schema extends EmbeddedSchemaDefinition> = {
  replicated: {
    query: EmbeddedQueryBuilder<ReplicatedDataModel<Schema>, "public">;
    mutation: EmbeddedMutationBuilder<ReplicatedDataModel<Schema>, "public">;
    internalQuery: EmbeddedQueryBuilder<ReplicatedDataModel<Schema>, "internal">;
    internalMutation: EmbeddedMutationBuilder<ReplicatedDataModel<Schema>, "internal">;
  };
  remote: {
    query: EmbeddedQueryBuilder<ServerDataModel<Schema>, "public">;
    mutation: RemoteMutationBuilder<ServerDataModel<Schema>, "public">;
    action: RemoteActionBuilder<ServerDataModel<Schema>, "public">;
    internalQuery: EmbeddedQueryBuilder<ServerDataModel<Schema>, "internal">;
    internalMutation: RemoteMutationBuilder<ServerDataModel<Schema>, "internal">;
    internalAction: RemoteActionBuilder<ServerDataModel<Schema>, "internal">;
  };
  pull: ReturnType<typeof buildPull>;
  push: ReturnType<typeof buildPush>;
  upload: ReturnType<typeof buildUpload>;
};

/**
 * Creates the replicated, remote, and synchronization functions for an embedded app.
 *
 * @typeParam Schema The placement-aware application schema.
 * @param options Component, schema, and optional function manifest bindings.
 * @returns Builders for application functions plus the pull, push, and upload endpoints.
 * @example
 * ```ts
 * const embedded = defineEmbedded({ component, schema, manifest });
 * export const { pull, push, replicated, remote } = embedded;
 * ```
 */
export function defineEmbedded<Schema extends EmbeddedSchemaDefinition>(
  options: DefineEmbeddedOptions<Schema>,
): DefinedEmbedded<Schema> {
  type Replicated = ReplicatedDataModel<Schema>;
  type Server = ServerDataModel<Schema>;
  const placements = embeddedSchemaMeta(options.schema as ConvexEmbeddedSchema);
  const tableNames = placements.replicatedTables;
  const crdtFields = schemaCrdtFields(options.schema);
  const requiredCrdtFields = schemaCrdtFields(options.schema, true);
  const analysis = analyzeEmbeddedSchema(options.schema as ConvexEmbeddedSchema);
  const storageIdPaths = new Map(
    Object.entries(analysis.storageIdPaths).map(([table, paths]) => [
      table,
      compileStorageIdPaths(paths),
    ]),
  );

  return {
    replicated: {
      query: buildQueryBuilder(
        queryGeneric,
        options.component,
        tableNames,
        crdtFields,
        requiredCrdtFields,
        placements,
        options.manifest,
      ) as EmbeddedQueryBuilder<Replicated, "public">,
      mutation: buildMutationBuilder(
        mutationGeneric,
        options.component,
        tableNames,
        crdtFields,
        requiredCrdtFields,
        storageIdPaths,
        placements,
        options.manifest,
      ) as EmbeddedMutationBuilder<Replicated, "public">,
      internalQuery: buildQueryBuilder(
        internalQueryGeneric,
        options.component,
        tableNames,
        crdtFields,
        requiredCrdtFields,
        placements,
        options.manifest,
      ) as EmbeddedQueryBuilder<Replicated, "internal">,
      internalMutation: buildMutationBuilder(
        internalMutationGeneric,
        options.component,
        tableNames,
        crdtFields,
        requiredCrdtFields,
        storageIdPaths,
        placements,
        options.manifest,
      ) as EmbeddedMutationBuilder<Replicated, "internal">,
    },
    remote: {
      query: buildRemoteBuilder(queryGeneric) as EmbeddedQueryBuilder<Server, "public">,
      mutation: buildRemoteBuilder(mutationGeneric) as RemoteMutationBuilder<Server, "public">,
      action: buildRemoteBuilder(actionGeneric) as RemoteActionBuilder<Server, "public">,
      internalQuery: buildRemoteBuilder(internalQueryGeneric) as EmbeddedQueryBuilder<
        Server,
        "internal"
      >,
      internalMutation: buildRemoteBuilder(internalMutationGeneric) as RemoteMutationBuilder<
        Server,
        "internal"
      >,
      internalAction: buildRemoteBuilder(internalActionGeneric) as RemoteActionBuilder<
        Server,
        "internal"
      >,
    },
    pull: buildPull(options.component, options.manifest),
    push: buildPush(options.component, tableNames, crdtFields, placements, options.manifest),
    upload: buildUpload(),
  };
}

function buildRemoteBuilder(
  base: QueryBuilder<any, any> | MutationBuilder<any, any> | ActionBuilder<any, any>,
) {
  return (definition: {
    args?: PropertyValidators | GenericValidator;
    returns?: PropertyValidators | GenericValidator;
    handler: (ctx: unknown, args: Record<string, unknown>) => unknown;
  }) => {
    const registered = base(definition as never) as unknown as EmbeddedRegisteredFunction;
    registered.__embeddedHandler = definition.handler;
    registered.__embeddedPlacement = "remote";
    return registered;
  };
}

function buildMutationBuilder(
  base: MutationBuilder<any, "public" | "internal">,
  component: EmbeddedComponent,
  tableNames: string[],
  crdtFields: Map<string, Map<string, CrdtKind>>,
  requiredCrdtFields: Map<string, Map<string, CrdtKind>>,
  storageIdPaths: Map<string, CompiledStorageIdPaths>,
  placements: EmbeddedSchemaPlacements,
  manifest?: FunctionManifest,
) {
  return (definition: {
    args?: PropertyValidators | GenericValidator;
    returns?: PropertyValidators | GenericValidator;
    crdt?: QueryCrdtDisclosure;
    handler: (ctx: EmbeddedMutationCtx<any>, args: Record<string, unknown>) => unknown;
  }) => {
    const args = asObjectValidator(definition.args ?? {}) as VObject<
      Record<string, unknown>,
      Record<string, GenericValidator>
    >;
    const disclosure = normalizeDisclosure(definition.crdt, crdtFields);
    if (Object.hasOwn(args.fields, REPLAY_FIELD)) {
      throw new Error(`Embedded mutation argument ${REPLAY_FIELD} is reserved.`);
    }
    const registered = base({
      args: args.extend({ [REPLAY_FIELD]: v.optional(replayEnvelopeValidator) }),
      returns: mutationReturnsValidator(definition.returns) as never,
      handler: async (ctx: GenericMutationCtx<any>, received: Record<string, unknown>) => {
        const capture = new WriteCapture(
          ctx.db,
          tableNames,
          crdtFields,
          requiredCrdtFields,
          storageIdPaths,
          placements,
          async (rows) => await ctx.runQuery(component.protocol.materialize, { rows }),
          disclosure,
        );
        const metadata = await ctx.meta.getFunctionMetadata();
        const functionName = metadata.name;
        if (metadata.visibility !== "public") {
          capture.rejectHostedCrdt();
          return await definition.handler(
            hostedIntentCtx(ctx, capture.db, tableNames, placements, manifest),
            received,
          );
        }
        const identity = await identityAttributeOf(ctx);
        const replay = received[REPLAY_FIELD] as ReplayEnvelope | undefined;
        if (replay === undefined) {
          capture.rejectHostedCrdt();
          return await definition.handler(
            hostedIntentCtx(ctx, capture.db, tableNames, placements, manifest),
            received,
          );
        }
        const { requestId } = await ctx.meta.getRequestMetadata();
        if (replay.tokenHash !== (await hashValue({ requestId, functionName }))) {
          throw new Error("Embedded replay envelope does not belong to this request.");
        }

        const runtime = normalizeRuntime(replay.runtime);
        const authoredArgs = { ...received };
        delete authoredArgs[REPLAY_FIELD];
        const fingerprint = replay.fingerprint;
        const witnessState = await inspectWitnesses(
          ctx,
          tableNames,
          crdtFields,
          replay.reads,
          placements,
          disclosure,
        );
        const mutationId = replay.mutationId;
        const effects = new EffectCursor(capture, replay.crdt, crdtFields);
        const schedules = new ScheduleCapture(ctx.scheduler, mutationId, replay.schedules);
        const uploads = new UploadCapture(ctx.storage, mutationId, replay.uploads);
        const db = effects.writer();
        const revisions = new RevisionCapture(
          capture,
          ctx.runMutation.bind(ctx) as RevisionRunMutation,
          ctx.runQuery.bind(ctx) as RevisionRunQuery,
          component,
          replay,
          tableNames,
          placements,
          manifest,
        );
        const appCtx = {
          ...ctx,
          db,
          runQuery: replicatedMutationQuery(ctx, tableNames, placements, manifest),
          runMutation: revisions.runMutation,
          scheduler: schedules.writer(),
          storage: uploads.writer(),
        } as EmbeddedMutationCtx<any>;
        let result: unknown;
        try {
          result = await withEntropy(replay.mutationTime, replay.randomSeed, () =>
            definition.handler(appCtx, authoredArgs),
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
        const crdtOnlyRows = capture.crdtOnlyRows();
        const authoritative = changes.filter(
          (change) => !crdtOnlyRows.has(`${change.table}\u0000${change.rowId}`),
        );
        if (replay) {
          const normalizedResult = normalizeMutationResult(
            result ?? null,
            mutationId,
            capture.inserts(),
            schedules.ids(),
            uploads.urls(),
            validatorIdReferences(definition.returns, result),
            {},
            new Map(Array.from(crdtFields, ([table, fields]) => [table, new Set(fields.keys())])),
            validatorIdValues(definition.args, authoredArgs),
          );
          const authoritativeResultHash = await hashValue(normalizedResult);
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
        const committed = (await ctx
          .runMutation(component.protocol.commit, {
            request: {
              kind: "apply",
              replicaId: replay.replicaId,
              commitSeq: replay.commitSeq,
              consumedSeq: replay.consumedSeq,
              replayId: replay.replayId,
              fingerprint,
              logicalFingerprint: replay.logicalFingerprint,
              tokenHash: replay.tokenHash,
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
                      witnesses: witnessState.crdt.filter(
                        ({ table, rowId }) => !revisions.hasRestore(table, rowId),
                      ),
                    },
              settlement,
              changes: authoritative,
              crdt: effects.all(),
              files: await capture.files(),
            },
          })
          .catch(async (error: unknown) => {
            const failure = componentFailure(error);
            if (!failure) throw error;
            throw replayFailure(failure.code, failure.targets, failure.reason);
          })) as Settlement;
        return { kind: "embeddedReplay", result: result ?? null, settlement: committed };
      },
    } as never) as RegisteredMutation<any, any, any> & EmbeddedRegisteredFunction;
    registered.__embeddedHandler =
      definition.handler as EmbeddedRegisteredFunction["__embeddedHandler"];
    registered.__embeddedPlacement = "replicated";
    registered.__embeddedCrdtDisclosure = disclosure;
    return registered;
  };
}

const scheduleRefValidator = v.object({
  mutationId: v.string(),
  ordinal: v.number(),
});

const readWitnessValidator = v.union(
  pointReadWitnessValidator,
  v.object({
    kind: v.literal("range"),
    table: v.string(),
    index: v.string(),
    equality: v.array(
      v.object({ field: v.string(), value: v.any(), commitTs: v.optional(v.literal(true)) }),
    ),
    limit: v.optional(v.number()),
    lower: v.optional(readBoundValidator),
    upper: v.optional(readBoundValidator),
    order: v.union(v.literal("asc"), v.literal("desc")),
    membersHash: v.string(),
  }),
);

const replayValidator = v.object({
  replicaId: v.string(),
  commitSeq: v.int64(),
  consumedSeq: v.int64(),
  mutationId: v.string(),
  replayId: v.string(),
  logicalFingerprint: v.string(),
  runtime: v.object({
    schemaHash: v.string(),
    moduleGraphHash: v.string(),
    contractId: v.string(),
  }),
  resultHash: v.string(),
  mutationTime: v.number(),
  randomSeed: v.string(),
  inserts: v.array(insertRefValidator),
  reads: v.array(readWitnessValidator),
  schedules: v.array(scheduleRefValidator),
  uploads: v.array(v.object({ mutationId: v.string(), ordinal: v.number() })),
  crdt: v.array(crdtEffectValidator),
  revisionCheckpoints: v.array(revisionCheckpointValidator),
});

/** What the push hands its replicated mutation: the client's replay plus what the push derived. */
const replayEnvelopeValidator = v.object({
  ...replayValidator.fields,
  fingerprint: v.string(),
  tokenHash: v.string(),
});

const conflictSettlementErrorValidator = v.object({
  code: v.literal("EMBEDDED_CONFLICT"),
  reason: v.optional(v.string()),
});
const rejectedSettlementErrorValidator = v.object({
  code: v.union(v.literal("EMBEDDED_REJECTED"), v.literal("EMBEDDED_DIVERGENCE")),
  reason: v.optional(v.string()),
});
const rebaseSettlementErrorValidator = v.object({ code: v.literal("EMBEDDED_REBASE") });

const settlementValidator = v.union(
  v.object({ ...settlementFields, outcome: v.literal("applied"), result: v.any() }),
  v.object({
    ...settlementFields,
    outcome: v.literal("conflict"),
    error: conflictSettlementErrorValidator,
  }),
  v.object({
    ...settlementFields,
    outcome: v.literal("rejected"),
    error: rejectedSettlementErrorValidator,
  }),
  v.object({
    ...settlementFields,
    outcome: v.literal("rebase"),
    error: rebaseSettlementErrorValidator,
  }),
);

const wireSettlementValidator = settlementValidator;

type RevisionRunMutation = (
  ref: FunctionReference<
    "mutation",
    "public" | "internal",
    Record<string, unknown>,
    unknown,
    string | undefined
  >,
  args: Record<string, unknown>,
) => Promise<unknown>;

type RevisionRunQuery = (
  ref: FunctionReference<
    "query",
    "public" | "internal",
    Record<string, unknown>,
    unknown,
    string | undefined
  >,
  args: Record<string, unknown>,
) => Promise<unknown>;

type RevisionExpectation = {
  table: string;
  rowId: string;
  deleted: boolean;
  value?: Record<string, unknown>;
};

class RevisionCapture {
  private readonly expectations: RevisionExpectation[] = [];
  private readonly createReplay: Parameters<RevisionRunMutation>[0];
  private readonly checkpoints = new Map<number, RevisionCheckpoint>();
  private nextCheckpointOrdinal = 0;
  private nextOrdinal = 0;
  private readonly prefix: string;
  private readonly get: Parameters<RevisionRunQuery>[0];
  private readonly retain: Parameters<RevisionRunMutation>[0];

  constructor(
    private readonly capture: WriteCapture,
    private readonly invoke: RevisionRunMutation,
    private readonly inspect: RevisionRunQuery,
    component: EmbeddedComponent,
    private readonly replay: ReplayEnvelope | null,
    private readonly tableNames: string[],
    private readonly placements: EmbeddedSchemaPlacements,
    private readonly manifest?: FunctionManifest,
  ) {
    const create = component.rev.create as Parameters<RevisionRunMutation>[0];
    const path = referencePath(create);
    if (!path?.endsWith("/rev/create")) {
      throw new Error("Embedded revision component reference is malformed.");
    }
    this.prefix = path.slice(0, -"/rev/create".length);
    this.get = component.rev.get as Parameters<RevisionRunQuery>[0];
    this.createReplay = (
      component.rev as unknown as Record<string, Parameters<RevisionRunMutation>[0]>
    ).createReplay;
    this.retain = (
      component.rev as unknown as Record<string, Parameters<RevisionRunMutation>[0]>
    ).retain;
    for (const checkpoint of replay?.revisionCheckpoints ?? []) {
      if (this.checkpoints.has(checkpoint.ordinal)) {
        throw new Error(`Duplicate revision checkpoint ordinal ${checkpoint.ordinal}.`);
      }
      this.checkpoints.set(checkpoint.ordinal, checkpoint);
    }
  }

  private readonly invoked: RevisionRunMutation = async (ref, args) => {
    try {
      return await this.invoke(ref, args);
    } finally {
      this.capture.clearMaterialized();
    }
  };

  readonly runMutation: RevisionRunMutation = async (ref, args) => {
    const operation = this.operation(ref);
    if (operation === "create") {
      const current = await this.current(args);
      const requested = projectRevisionExpectation(
        this.placements,
        this.tableNames,
        revisionExpectation(args),
      );
      if (!sameRevisionValue(current, requested)) {
        throw new Error("rev.create must match the document visible in the current transaction.");
      }
      const ordinal = this.nextOrdinal;
      const replay = this.replay
        ? {
            createdAt: this.replay.mutationTime,
            mutationId: this.replay.mutationId,
            ordinal,
          }
        : undefined;
      this.nextOrdinal += 1;
      const snapshots = this.captured("create", requested);
      const result = await this.invoked(replay ? this.createReplay : ref, {
        ...revisionArgs(args, requested),
        ...(replay ? { replay } : {}),
        ...(snapshots === undefined ? {} : { snapshots }),
      });
      return this.projectResult(result);
    }
    if (operation === "retain") {
      const requested = projectRevisionExpectation(
        this.placements,
        this.tableNames,
        revisionExpectation(args),
      );
      const snapshots = this.captured("retain", requested);
      return this.projectResult(
        await this.invoked(ref, {
          ...revisionArgs(args, requested),
          ...(snapshots === undefined ? {} : { snapshots }),
        }),
      );
    }
    if (operation === undefined) {
      if (!isEmbeddedComponentReference(ref)) {
        assertReplicatedReference(this.manifest, ref, "mutation");
        throw new Error(
          "Embedded replicated mutations cannot call nested app mutations until their writes can join the parent replay capture.",
        );
      }
      return await this.invoked(ref, args);
    }
    if (operation !== "restore") return await this.invoked(ref, args);

    const displaced = await this.current(args);
    const selected = this.projectResult(await this.inspect(this.get, args));
    if (selected === null) throw new Error("Revision not found.");
    const target = revisionExpectation(selected as Record<string, unknown>);
    if (!sameRevisionValue(displaced, target)) {
      const snapshots = this.captured("retain", displaced);
      await this.invoked(this.retain, {
        ...displaced,
        origin: "displaced",
        ...(snapshots === undefined ? {} : { snapshots }),
      });
    }
    const result = this.projectResult(await this.invoked(ref, args));
    this.capture.revisionRestore(target);
    this.expectations.push(target);
    return result;
  };

  private projectResult(result: unknown): unknown {
    return projectRevision(this.placements, this.tableNames, result);
  }

  async finish(): Promise<void> {
    if (this.checkpoints.size > 0) {
      throw new Error("Mutation carried unconsumed revision checkpoints.");
    }
    for (const expectation of this.expectations) {
      const current = await this.current(expectation);
      if (!sameRevisionValue(current, expectation)) {
        throw new Error(
          expectation.deleted
            ? "rev.restore must be followed by the matching document delete."
            : "rev.restore must be followed by the matching document replace.",
        );
      }
    }
  }

  hasRestore(table: string, rowId: string): boolean {
    return this.expectations.some(
      (expectation) => expectation.table === table && expectation.rowId === rowId,
    );
  }

  private operation(ref: Parameters<RevisionRunMutation>[0]): string | undefined {
    const path = referencePath(ref);
    const prefix = `${this.prefix}/rev/`;
    return path?.startsWith(prefix) ? path.slice(prefix.length) : undefined;
  }

  private async current(args: Record<string, unknown>): Promise<RevisionExpectation> {
    const table = String(args.table);
    const rowId = String(args.rowId);
    const current = (await this.capture.db.get(rowId as never)) as Record<string, unknown> | null;
    return current === null
      ? { table, rowId, deleted: true }
      : projectRevisionExpectation(this.placements, this.tableNames, {
          table,
          rowId,
          deleted: false,
          value: withoutSystemFields(current),
        });
  }

  /** The CRDT snapshots the replay carried for its next revision checkpoint, in order. */
  private captured(
    operation: RevisionCheckpoint["operation"],
    revision: RevisionExpectation,
  ): RevisionCheckpoint["snapshots"] | undefined {
    if (!this.replay) return undefined;
    const ordinal = this.nextCheckpointOrdinal;
    this.nextCheckpointOrdinal += 1;
    const checkpoint = this.checkpoints.get(ordinal);
    if (!checkpoint) throw new Error(`Missing revision checkpoint ordinal ${ordinal}.`);
    this.checkpoints.delete(ordinal);
    if (checkpoint.operation !== operation) {
      throw new Error(`Revision checkpoint ${ordinal} has the wrong operation.`);
    }
    if (checkpoint.table !== revision.table) {
      throw new Error(`Revision checkpoint ${ordinal} targets the wrong table.`);
    }
    if (checkpoint.rowId !== revision.rowId) {
      throw new Error(`Revision checkpoint ${ordinal} targets the wrong row.`);
    }
    if (revision.deleted && checkpoint.snapshots.length > 0) {
      throw new Error("A deleted revision cannot carry CRDT checkpoints.");
    }
    if (checkpoint.snapshots.length > 1_024) {
      throw new Error("Revision has too many CRDT fields.");
    }
    const fields = new Set<string>();
    for (const snapshot of checkpoint.snapshots) {
      if (fields.has(snapshot.field)) {
        throw new Error(`Duplicate revision checkpoint field ${snapshot.field}.`);
      }
      fields.add(snapshot.field);
    }
    return checkpoint.snapshots;
  }
}

const TO_REFERENCE_PATH = Symbol.for("toReferencePath");

function referencePath(ref: unknown): string | undefined {
  if (typeof ref !== "object" || ref === null) return undefined;
  const path = (ref as Record<PropertyKey, unknown>)[TO_REFERENCE_PATH];
  return typeof path === "string" ? path : undefined;
}

function revisionExpectation(args: Record<string, unknown>): RevisionExpectation {
  return {
    table: String(args.table),
    rowId: String(args.rowId),
    deleted: args.deleted === true,
    ...(args.deleted === true ? {} : { value: args.value as Record<string, unknown> }),
  };
}

function revisionArgs(
  args: Record<string, unknown>,
  revision: RevisionExpectation,
): Record<string, unknown> {
  const projected: Record<string, unknown> = {
    ...args,
    table: revision.table,
    rowId: revision.rowId,
  };
  if (revision.deleted) {
    delete projected.value;
  } else {
    projected.value = revision.value;
  }
  return projected;
}

function valueAtPath(value: unknown, path: string): unknown {
  let current = value;
  for (const part of path.split(".")) {
    if (current === null || typeof current !== "object" || Array.isArray(current)) return undefined;
    current = (current as Record<string, unknown>)[part];
  }
  return current;
}

function withoutSystemFields(document: Record<string, unknown>): Record<string, unknown> {
  const { _id, _creationTime, ...value } = document;
  return value;
}

function sameRevisionValue(left: RevisionExpectation, right: RevisionExpectation): boolean {
  return (
    left.table === right.table &&
    left.rowId === right.rowId &&
    left.deleted === right.deleted &&
    (left.deleted || canonicalJson(left.value) === canonicalJson(right.value))
  );
}

const currentRuntimeRequestValidator = v.object({
  schemaHash: v.string(),
  moduleGraphHash: v.string(),
  contractId: v.literal(CURRENT_WIRE_CONTRACT_ID),
});
const runtimeRequestValidator = currentRuntimeRequestValidator;

const pullRequestValidator = v.union(
  v.object({
    kind: v.literal("identity"),
    contractIds: v.array(v.string()),
  }),
  v.object({
    kind: v.literal("live"),
    functionName: v.string(),
    args: v.any(),
    runtime: runtimeRequestValidator,
  }),
  v.object({
    kind: v.literal("checkpoint"),
    functionName: v.string(),
    args: v.any(),
    runtime: runtimeRequestValidator,
    table: v.string(),
    rowId: v.string(),
    field: v.string(),
    checkpointId: v.string(),
    epoch: v.number(),
    cursor: v.union(v.string(), v.null()),
  }),
  v.object({
    kind: v.literal("causal"),
    functionName: v.string(),
    args: v.any(),
    runtime: runtimeRequestValidator,
    table: v.string(),
    rowId: v.string(),
    field: v.string(),
    epoch: v.number(),
    cursor: v.union(v.string(), v.null()),
  }),
  v.object({
    kind: v.literal("cursor"),
    functionName: v.string(),
    args: v.any(),
    runtime: runtimeRequestValidator,
    path: v.string(),
    boundary: v.object({
      rowId: v.string(),
      values: v.array(
        v.union(
          v.object({ field: v.string(), value: v.any() }),
          v.object({ field: v.string(), missing: v.literal(true) }),
        ),
      ),
    }),
    cursor: v.union(v.string(), v.null()),
  }),
);

const pushRequestValidator = v.union(
  v.object({
    kind: v.literal("mutation"),
    functionName: v.string(),
    args: v.any(),
    afterImages: v.array(
      v.union(
        v.object({
          content: v.literal("value"),
          table: v.string(),
          rowId: v.string(),
          value: v.any(),
        }),
        v.object({
          content: v.literal("deleted"),
          table: v.string(),
          rowId: v.string(),
        }),
      ),
    ),
    ...replayValidator.fields,
  }),
  v.object({
    kind: v.literal("progress"),
    replicaId: v.string(),
    consumedSeq: v.int64(),
    runtime: currentRuntimeRequestValidator,
  }),
);
const uploadRequestValidator = v.object({
  localStorageId: v.string(),
  sha256: v.string(),
  size: v.number(),
  contentType: v.optional(v.string()),
  runtime: currentRuntimeRequestValidator,
});

function buildUpload() {
  return mutationGeneric({
    args: uploadRequestValidator,
    returns: v.object({ uploadUrl: v.string() }),
    handler: async (ctx, args) => {
      normalizeRuntime(args.runtime);
      if ((await ctx.auth.getUserIdentity()) === null) {
        throw new ConvexError("UNAUTHENTICATED");
      }
      assertUploadRequest(args);
      return { uploadUrl: await ctx.storage.generateUploadUrl() };
    },
  });
}

function assertUploadRequest(args: { localStorageId: string; sha256: string; size: number }): void {
  if (args.localStorageId.length === 0) {
    throw new ConvexError({
      code: "EMBEDDED_UPLOAD_INVALID",
      message: "Embedded upload localStorageId must not be empty.",
    });
  }
  if (!/^[0-9a-f]{64}$/.test(args.sha256)) {
    throw new ConvexError({
      code: "EMBEDDED_UPLOAD_INVALID",
      message: "Embedded upload sha256 must be a lowercase 64-character hex digest.",
    });
  }
  if (!Number.isSafeInteger(args.size) || args.size < 0) {
    throw new ConvexError({
      code: "EMBEDDED_UPLOAD_INVALID",
      message: "Embedded upload size must be a nonnegative safe integer.",
    });
  }
}

function buildPull(component: EmbeddedComponent, manifest?: FunctionManifest) {
  return queryGeneric({
    args: { request: pullRequestValidator },
    returns: v.union(
      v.object({
        identity: v.any(),
        identityKey: v.optional(v.string()),
        contractId: v.literal(CURRENT_WIRE_CONTRACT_ID),
      }),
      v.object({
        members: v.array(v.object({ table: v.string(), rowId: v.string() })),
        changes: v.array(pullChangeValidator),
        crdt: v.array(pullCrdtValidator),
        result: v.any(),
        resultRows: v.array(resultRowValidator),
      }),
      v.object({
        checkpoint: crdtCheckpointManifestValidator,
        chunks: v.array(v.object({ ordinal: v.number(), bytes: v.bytes(), hash: v.string() })),
        effects: v.array(
          v.object({
            effectId: v.string(),
            cursor: v.string(),
            bytes: v.bytes(),
            hash: v.string(),
          }),
        ),
        continueCursor: v.union(v.string(), v.null()),
        isDone: v.boolean(),
      }),
      v.object({
        effects: v.array(
          v.object({
            effectId: v.string(),
            cursor: v.string(),
            bytes: v.bytes(),
            hash: v.string(),
          }),
        ),
        continueCursor: v.union(v.string(), v.null()),
        isDone: v.boolean(),
      }),
      v.object({ kind: v.literal("stale") }),
      v.object({
        found: v.boolean(),
        cursor: v.union(v.string(), v.null()),
        isDone: v.boolean(),
      }),
    ),
    handler: async (ctx, { request: args }) => {
      if (args.kind === "identity") {
        const contractId = selectWireContractId(args.contractIds);
        if (contractId === undefined) {
          throw new ConvexError({
            code: EMBEDDED_PROTOCOL_MISMATCH,
            expected: [CURRENT_WIRE_CONTRACT_ID],
            message: "Embedded identity request has no supported wire contract.",
            received: args.contractIds,
          });
        }
        const identity = await ctx.auth.getUserIdentity();
        return {
          identity,
          ...(identity ? { identityKey: await hashValue(identity.tokenIdentifier) } : {}),
          contractId,
        };
      }
      const runtime = normalizeRuntime(args.runtime);
      assertReplicatedTarget(manifest, args.functionName, "query");
      if (args.kind === "cursor") {
        const queryArgs = paginationArgs(args.args, args.path, args.cursor);
        const { result, rows } = await invokeQueryCapture(
          ctx,
          component,
          args.functionName,
          queryArgs,
        );
        const page = paginationResult(result);
        const row = page.page[0];
        if (row && !rows.some((member) => member.rowId === row._id)) {
          throw new Error("Embedded cursor result is outside captured query membership.");
        }
        return {
          found: row !== undefined && cursorBoundaryMatches(row, args.boundary),
          cursor: page.continueCursor,
          isDone: page.isDone,
        };
      }
      const { result, rows } = await invokeQueryCapture(
        ctx,
        component,
        args.functionName,
        args.args,
      );
      if (args.kind === "checkpoint") {
        if (!replicatedCrdtRow(rows, args)) return { kind: "stale" as const };
        return await ctx.runQuery(component.protocol.checkpointRead, {
          table: args.table,
          rowId: args.rowId,
          field: args.field,
          checkpointId: args.checkpointId,
          epoch: args.epoch,
          cursor: args.cursor,
        });
      }
      if (args.kind === "causal") {
        if (!replicatedCrdtRow(rows, args)) return { kind: "stale" as const };
        return await ctx.runQuery(component.protocol.causalRead, {
          table: args.table,
          rowId: args.rowId,
          field: args.field,
          epoch: args.epoch,
          cursor: args.cursor,
        });
      }
      return await completeQueryRows(ctx, component, runtime, rows, result);
    },
  });
}

function cursorBoundaryMatches(
  row: { _id: string },
  boundary: {
    rowId: string;
    values: Array<{ field: string; value: unknown } | { field: string; missing: true }>;
  },
): boolean {
  if (row._id !== boundary.rowId) return false;
  return boundary.values.every((expected) => {
    const actual = valueAtPath(row, expected.field);
    return "missing" in expected
      ? actual === undefined
      : canonicalJson(actual) === canonicalJson(expected.value);
  });
}

function paginationArgs(args: unknown, path: string, cursor: string | null) {
  const value = structuredClone(args);
  const segments = jsonPointerSegments(path);
  if (segments.at(-1) !== "cursor") {
    throw new Error("Embedded cursor resolution path must address pagination cursor.");
  }
  let parent: unknown = value;
  for (const segment of segments.slice(0, -1)) {
    if (parent === null || typeof parent !== "object") {
      throw new Error("Embedded cursor resolution path is missing.");
    }
    parent = Array.isArray(parent)
      ? parent[Number(segment)]
      : (parent as Record<string, unknown>)[segment];
  }
  if (parent === null || typeof parent !== "object" || Array.isArray(parent)) {
    throw new Error("Embedded cursor resolution target is not pagination options.");
  }
  const pagination = parent as Record<string, unknown>;
  if (typeof pagination.numItems !== "number") {
    throw new Error("Embedded cursor resolution requires standard pagination options.");
  }
  pagination.cursor = cursor;
  pagination.numItems = 1;
  return value;
}

function paginationResult(result: unknown): {
  page: Array<{ _id: string }>;
  continueCursor: string;
  isDone: boolean;
} {
  if (result === null || typeof result !== "object" || Array.isArray(result)) {
    throw new Error("Embedded cursor target must return a pagination result.");
  }
  const value = result as Record<string, unknown>;
  if (
    !Array.isArray(value.page) ||
    value.page.length > 1 ||
    typeof value.continueCursor !== "string" ||
    typeof value.isDone !== "boolean" ||
    value.page.some((row) => row === null || typeof row !== "object" || typeof row._id !== "string")
  ) {
    throw new Error("Embedded cursor target changed the standard pagination result.");
  }
  return value as {
    page: Array<{ _id: string }>;
    continueCursor: string;
    isDone: boolean;
  };
}

function jsonPointerSegments(pointer: string): string[] {
  if (!pointer.startsWith("/")) throw new Error("Invalid Embedded JSON pointer.");
  return pointer
    .split("/")
    .slice(1)
    .map((part) => part.replaceAll("~1", "/").replaceAll("~0", "~"));
}

function buildPush(
  component: EmbeddedComponent,
  tableNames: string[],
  crdtFields: Map<string, Map<string, CrdtKind>>,
  placements: EmbeddedSchemaPlacements,
  manifest?: FunctionManifest,
) {
  return mutationGeneric({
    args: { request: pushRequestValidator },
    returns: v.union(wireSettlementValidator, v.null()),
    handler: async (ctx, { request: args }): Promise<WireSettlement | null> => {
      if (args.kind === "progress") {
        assertReplicaId(args.replicaId);
        normalizeRuntime(args.runtime);
        const identity = await identityAttributeOf(ctx);
        await ctx.runMutation(component.protocol.progress, {
          replicaId: args.replicaId,
          consumedSeq: args.consumedSeq,
          ...(identity === null ? {} : { identity }),
        });
        return null;
      }
      const runtime = normalizeRuntime(args.runtime);
      if (args.kind === "mutation") {
        assertReplicaId(args.replicaId);
        const identity = await identityAttributeOf(ctx);
        const { requestId } = await ctx.meta.getRequestMetadata();
        const fingerprint = await hashValue({
          functionName: args.functionName,
          args: args.args,
          resultHash: args.resultHash,
          inserts: args.inserts,
          reads: args.reads,
          mutationTime: args.mutationTime,
          randomSeed: args.randomSeed,
          schedules: args.schedules,
          uploads: args.uploads,
          crdt: args.crdt,
          revisionCheckpoints: args.revisionCheckpoints,
          afterImages: args.afterImages,
        });
        const logicalFingerprint = await hashValue({
          functionName: args.functionName,
          args: args.args,
        });
        const tokenHash = await hashValue({ requestId, functionName: args.functionName });
        // The envelope rides in the replicated mutation's own arguments: the wrapper reads it,
        // replays the mutation under it, and commits it in one component call. Nothing is
        // staged ahead of the mutation and nothing is consumed after it.
        const envelope: ReplayEnvelope = {
          replicaId: args.replicaId,
          commitSeq: args.commitSeq,
          consumedSeq: args.consumedSeq,
          mutationId: args.mutationId,
          replayId: args.replayId,
          fingerprint,
          logicalFingerprint,
          tokenHash,
          runtime,
          resultHash: args.resultHash,
          mutationTime: args.mutationTime,
          randomSeed: args.randomSeed,
          reads: args.reads,
          inserts: args.inserts,
          schedules: args.schedules,
          uploads: args.uploads,
          crdt: args.crdt,
          revisionCheckpoints: args.revisionCheckpoints,
        };

        const target = makeFunctionReference<"mutation", Record<string, unknown>, unknown>(
          args.functionName,
        );
        try {
          assertReplicatedTarget(manifest, args.functionName, "mutation");
          assertWireAfterImages(args.afterImages, placements);
          if (Object.hasOwn(args.args, REPLAY_FIELD)) {
            throw new Error(`Embedded mutation argument ${REPLAY_FIELD} is reserved.`);
          }
          const result = await ctx.runMutation(target, {
            ...(args.args as Record<string, unknown>),
            [REPLAY_FIELD]: envelope,
          });
          if (!isEmbeddedReplayResult(result)) {
            throw new ConvexError({
              code: "EMBEDDED_INELIGIBLE_FUNCTION",
              message: "Only mutations created by defineEmbedded can be replayed.",
            });
          }
          return encodeSettlement(
            withCarriedEffectRows(args.crdt, normalizeSettlement(result.settlement)),
          );
        } catch (error) {
          const duplicate = duplicateSettlement(error);
          if (duplicate !== null) {
            return encodeSettlement(
              withCarriedEffectRows(
                args.crdt,
                normalizeSettlement(
                  await refreshAppliedSettlement(
                    ctx,
                    duplicate,
                    tableNames,
                    crdtFields,
                    placements,
                  ),
                ),
              ),
            );
          }
          const failure = embeddedFailure(error) ?? {
            code: "EMBEDDED_REJECTED" as const,
            targets: [],
            reason: error instanceof Error ? error.message : String(error),
          };
          const outcome =
            failure.code === "EMBEDDED_CONFLICT"
              ? "conflict"
              : failure.code === "EMBEDDED_REBASE"
                ? "rebase"
                : "rejected";
          const targets = outcome === "rejected" ? [] : uniqueTargets(failure.targets);
          if (outcome === "conflict") {
            console.warn(
              `embedded push ${args.mutationId} (${args.functionName}) conflicted: ${failure.reason ?? "no witness detail"}`,
            );
          }
          const changes = await authoritativeChanges(
            ctx,
            targets,
            tableNames,
            crdtFields,
            placements,
          );
          const targetKeys = new Set(targets.map(({ table, rowId }) => `${table}\u0000${rowId}`));
          const revisions: RevisionCandidate[] =
            outcome === "rebase"
              ? []
              : await divergentRevisionCandidates(
                  args.afterImages.filter((candidate) =>
                    targetKeys.has(`${candidate.table}\u0000${candidate.rowId}`),
                  ),
                  changes,
                  crdtFields,
                );
          const settlement = failureSettlement(args.mutationId, failure.code, failure.reason);
          return encodeSettlement(
            normalizeSettlement(
              (await ctx.runMutation(component.protocol.commit, {
                request: {
                  kind: "failure",
                  replicaId: args.replicaId,
                  commitSeq: args.commitSeq,
                  consumedSeq: args.consumedSeq,
                  replayId: args.replayId,
                  fingerprint,
                  logicalFingerprint,
                  tokenHash,
                  runtime,
                  ...(identity === null ? {} : { identity }),
                  settlement,
                  changes,
                  revisions,
                },
              })) as Settlement,
            ),
          );
        }
      }
      throw new Error("Unknown Embedded protocol push.");
    },
  });
}

function normalizeSettlement(settlement: Settlement): Settlement {
  switch (settlement.outcome) {
    case "applied":
      return settlement;
    case "conflict":
      return { ...settlement, error: { code: "EMBEDDED_CONFLICT" } };
    case "rebase":
      return { ...settlement, error: { code: "EMBEDDED_REBASE" } };
    case "rejected": {
      const code = readSettlementErrorCode(settlement.error);
      const reason = readSettlementErrorReason(settlement.error);
      return {
        ...settlement,
        error: {
          code: code === "EMBEDDED_DIVERGENCE" ? "EMBEDDED_DIVERGENCE" : "EMBEDDED_REJECTED",
          ...(reason === undefined ? {} : { reason }),
        },
      };
    }
  }
}

function withCarriedEffectRows(
  carried: Array<{ effectId: string; rowId: string }>,
  settlement: Settlement,
): Settlement {
  if (carried.length === 0 || (settlement.crdt?.length ?? 0) === 0) return settlement;
  const rows = new Map(carried.map((effect) => [effect.effectId, effect.rowId]));
  return {
    ...settlement,
    crdt: settlement.crdt.map((effect) => ({
      ...effect,
      rowId: rows.get(effect.effectId) ?? effect.rowId,
    })),
  };
}

function encodeSettlement(settlement: Settlement): WireSettlement {
  return settlement;
}

function failureSettlement(
  mutationId: string,
  code: ReplayFailureCode,
  reason?: string,
): FailureSettlementInput {
  const base = {
    mutationId,
    inserts: [],
    schedules: [],
    uploads: [],
    revisions: [],
  };
  switch (code) {
    case "EMBEDDED_CONFLICT": {
      const bounded = boundedRejectionReason(reason);
      return {
        ...base,
        outcome: "conflict",
        error: { code, ...(bounded === undefined ? {} : { reason: bounded }) },
      };
    }
    case "EMBEDDED_REBASE":
      return { ...base, outcome: "rebase", error: { code } };
    case "EMBEDDED_DIVERGENCE":
    case "EMBEDDED_REJECTED": {
      const bounded = boundedRejectionReason(reason);
      return {
        ...base,
        outcome: "rejected",
        error: { code, ...(bounded === undefined ? {} : { reason: bounded }) },
      };
    }
  }
}

function boundedRejectionReason(reason: string | undefined): string | undefined {
  if (reason === undefined || reason.length === 0) return undefined;
  return Array.from(reason).slice(0, REJECTION_REASON_MAX).join("");
}

function readSettlementErrorCode(error: unknown): string | undefined {
  if (error === null || typeof error !== "object" || Array.isArray(error)) return undefined;
  const code = (error as Record<string, unknown>).code;
  return typeof code === "string" ? code : undefined;
}

function readSettlementErrorReason(error: unknown): string | undefined {
  if (error === null || typeof error !== "object" || Array.isArray(error)) return undefined;
  const reason = (error as Record<string, unknown>).reason;
  return boundedRejectionReason(typeof reason === "string" ? reason : undefined);
}

function assertWireAfterImages(
  candidates: RevisionCandidate[],
  placements: EmbeddedSchemaPlacements,
): void {
  const replicated = new Set(placements.replicatedTables);
  for (const candidate of candidates) {
    if (!replicated.has(candidate.table)) {
      throw new ConvexError({
        code: "EMBEDDED_AFTER_IMAGE",
        message: `After-image addresses non-replicated table ${candidate.table}.`,
      });
    }
    if (
      candidate.content === "value" &&
      canonicalJson(
        projectWireDoc(placements, candidate.table, candidate.value as Record<string, unknown>),
      ) !== canonicalJson(candidate.value)
    ) {
      throw new ConvexError({
        code: "EMBEDDED_AFTER_IMAGE",
        message: `After-image contains non-replicated fields for ${candidate.table}.`,
      });
    }
  }
}

function mutationReturnsValidator(returns: PropertyValidators | GenericValidator | undefined) {
  if (returns === undefined) return undefined;
  return v.union(
    asObjectValidator(returns),
    v.object({
      kind: v.literal("embeddedReplay"),
      result: v.any(),
      settlement: settlementValidator,
    }),
  );
}

class WriteCapture {
  private readonly touched = new Map<
    string,
    {
      table: string;
      id: string;
      inserted: boolean;
      before: Record<string, unknown> | null;
      plain: boolean;
    }
  >();
  private readonly insertOrder: Array<{ table: string; id: string }> = [];
  private readonly initialCrdt = new Map<string, Map<string, unknown>>();
  private readonly materialized = new Map<string, Record<string, unknown>>();
  private readonly restoreGrants = new Map<string, RevisionExpectation>();
  private hostedOnly = false;
  readonly db: GenericDatabaseWriter<any>;

  constructor(
    private readonly real: GenericDatabaseWriter<any>,
    private readonly tableNames: string[],
    private readonly crdtFields: Map<string, Map<string, CrdtKind>>,
    private readonly requiredCrdtFields: Map<string, Map<string, CrdtKind>>,
    private readonly storageIdPaths: Map<string, CompiledStorageIdPaths>,
    private readonly placements: EmbeddedSchemaPlacements,
    private readonly hydrate: (
      rows: Array<{ table: string; rowId: string; fields: string[] }>,
    ) => Promise<Array<{ table: string; rowId: string; values: Record<string, unknown> }>>,
    private readonly disclosure?: QueryCrdtDisclosure,
  ) {
    this.db = this.writer();
  }

  inserts(): Array<{ ordinal: number; table: string; id: string }> {
    return this.insertOrder.map((insert, ordinal) => ({ ordinal, ...insert }));
  }

  inserted(table: string, id: string): boolean {
    return this.insertOrder.some((insert) => insert.table === table && insert.id === id);
  }

  withInitialCrdt(
    table: string,
    id: string,
    row: Record<string, unknown>,
  ): Record<string, unknown> {
    const initial = this.initialCrdt.get(`${table}\u0000${id}`);
    if (!initial) return row;
    const merged = { ...row };
    for (const [field, value] of initial) assignFieldPath(merged, field, value);
    return merged;
  }

  rejectHostedCrdt(): void {
    this.hostedOnly = true;
  }

  private assertHostedCrdtInsert(table: string, value: unknown): void {
    if (!this.hostedOnly) return;
    if (value === null || typeof value !== "object" || Array.isArray(value)) return;
    const declared = this.crdtFields.get(table);
    if (!declared) return;
    for (const field of declared.keys()) {
      if (readField(value, field) === undefined) continue;
      throw new ConvexError({
        code: "EMBEDDED_UNSUPPORTED",
        message: `A hosted insert cannot create the collaborative field ${table}.${field}: its initial causal state is authored by an Embedded client. Insert this row through a replicated mutation called from an Embedded client.`,
      });
    }
  }

  revisionRestore(expectation: RevisionExpectation): void {
    this.restoreGrants.set(`${expectation.table}\u0000${expectation.rowId}`, expectation);
  }

  clearMaterialized(): void {
    this.materialized.clear();
  }

  async changes() {
    const changes: Array<
      | { op: "put"; table: string; rowId: string; fields: unknown; contentHash: string }
      | { op: "del"; table: string; rowId: string; contentHash: string }
    > = [];
    for (const touched of this.touched.values()) {
      const row = await (this.real as any).get(touched.table, touched.id);
      if (row === null) {
        if (touched.inserted) continue;
        changes.push({
          op: "del",
          table: touched.table,
          rowId: touched.id,
          contentHash: await hashValue(null),
        });
      } else {
        const wire = projectWireDoc(this.placements, touched.table, row);
        changes.push({
          op: "put",
          table: touched.table,
          rowId: touched.id,
          fields: wire,
          contentHash: await hashDocument(wire, this.crdtFields.get(touched.table)?.keys()),
        });
      }
    }
    return changes;
  }

  crdtOnlyRows(): Set<string> {
    const keys = new Set<string>();
    for (const touched of this.touched.values()) {
      if (!touched.plain) keys.add(`${touched.table}\u0000${touched.id}`);
    }
    return keys;
  }

  initializers(): Array<{ table: string; rowId: string; field: string; value: unknown }> {
    const result: Array<{ table: string; rowId: string; field: string; value: unknown }> = [];
    for (const [row, fields] of this.initialCrdt) {
      const [table, rowId] = row.split("\u0000");
      for (const [field, value] of fields)
        result.push({ table: table!, rowId: rowId!, field, value });
    }
    return result;
  }

  async writeCrdt(effect: CrdtEffect): Promise<void> {
    await this.track(effect.table, effect.rowId, false);
  }

  async files(): Promise<Array<{ storageId: string; delta: number }>> {
    const deltas = new Map<string, number>();
    for (const touched of this.touched.values()) {
      const paths = this.storageIdPaths.get(touched.table);
      if (!paths) continue;
      const after = (await (this.real as any).get(touched.table, touched.id)) as Record<
        string,
        unknown
      > | null;
      const diff = diffStorageIds(
        readStorageIds(touched.before, paths),
        readStorageIds(after, paths),
      );
      for (const storageId of diff.dereferenced) {
        deltas.set(storageId, (deltas.get(storageId) ?? 0) - 1);
      }
      for (const storageId of diff.newlyReferenced) {
        deltas.set(storageId, (deltas.get(storageId) ?? 0) + 1);
      }
    }
    return Array.from(deltas, ([storageId, delta]) => ({ storageId, delta })).filter(
      (change) => change.delta !== 0,
    );
  }

  private writer(): GenericDatabaseWriter<any> {
    return new Proxy(this.real as object, {
      get: (target, property, receiver) => {
        if (property === "insert") {
          return async (table: string, value: unknown) => {
            assertReplicatedTable(this.tableNames, table);
            this.assertReplicatedWrite(table, value);
            this.assertHostedCrdtInsert(table, value);
            const id = await (this.real as any).insert(table, this.plainValue(table, value));
            this.recordInitialCrdt(table, id, value);
            this.trackInserted(table, id);
            this.insertOrder.push({ table, id });
            return id;
          };
        }
        if (["patch", "replace", "delete"].includes(String(property))) {
          return (...args: unknown[]) => this.write(String(property), args);
        }
        if (property === "get") {
          return async (...args: unknown[]) => {
            const row = await Reflect.apply(
              Reflect.get(target, property, receiver) as (...values: unknown[]) => unknown,
              target,
              args,
            );
            const table = args.length === 1 ? await this.tableOf(String(args[0])) : String(args[0]);
            return await this.project(table, row);
          };
        }
        if (property === "query") {
          return (table: string) => {
            assertReplicatedTable(this.tableNames, table);
            return this.projectQuery(table, (this.real as any).query(table));
          };
        }
        if (property === "table") {
          return (table: string) => this.scoped(table, (this.real as any).table(table));
        }
        const value = Reflect.get(target, property, receiver);
        return typeof value === "function" ? value.bind(target) : value;
      },
    }) as GenericDatabaseWriter<any>;
  }

  private scoped(table: string, scoped: any): any {
    assertReplicatedTable(this.tableNames, table);
    return new Proxy(scoped, {
      get: (target, property, receiver) => {
        if (property === "insert") {
          return async (value: unknown) => {
            this.assertReplicatedWrite(table, value);
            this.assertHostedCrdtInsert(table, value);
            const id = await target.insert(this.plainValue(table, value));
            this.recordInitialCrdt(table, id, value);
            this.trackInserted(table, id);
            this.insertOrder.push({ table, id });
            return id;
          };
        }
        if (["patch", "replace", "delete"].includes(String(property))) {
          return async (...args: unknown[]) => {
            const id = String(args[0]);
            const restore = this.isRevisionRestore(String(property), table, id, args[1]);
            if (property !== "delete" && !restore) {
              this.assertPlain(table, args[1]);
              this.assertReplicatedWrite(table, args[1]);
            }
            await this.track(table, id, true);
            if (property === "replace" && !restore) {
              const current = await target.get(id);
              args[1] = this.withPreservedRemoteCrdt(table, args[1], current);
            }
            if (property !== "delete") args[1] = this.plainValue(table, args[1]);
            const result = await target[property](...args);
            if (restore) this.restoreGrants.delete(`${table}\u0000${id}`);
            return result;
          };
        }
        if (property === "get") {
          return async (id: string) => await this.project(table, await target.get(id));
        }
        if (property === "query") {
          return () => this.projectQuery(table, target.query());
        }
        const value = Reflect.get(target, property, receiver);
        return typeof value === "function" ? value.bind(target) : value;
      },
    });
  }

  private async write(kind: string, args: unknown[]): Promise<unknown> {
    const qualified = args.length >= (kind === "delete" ? 2 : 3);
    const table = qualified ? String(args[0]) : await this.tableOf(String(args[0]));
    const id = String(args[qualified ? 1 : 0]);
    const value = args[qualified ? 2 : 1];
    const restore = this.isRevisionRestore(kind, table, id, value);
    if (kind !== "delete" && !restore) {
      this.assertPlain(table, value);
      this.assertReplicatedWrite(table, value);
    }
    await this.track(table, id, true);
    if (kind === "replace" && !restore) {
      const current = await (this.real as any).get(table, id);
      args[qualified ? 2 : 1] = this.withPreservedRemoteCrdt(table, value, current);
    }
    if (kind !== "delete")
      args[qualified ? 2 : 1] = this.plainValue(table, args[qualified ? 2 : 1]);
    const result = await (this.real as any)[kind](...args);
    if (restore) this.restoreGrants.delete(`${table}\u0000${id}`);
    return result;
  }

  private isRevisionRestore(kind: string, table: string, id: string, value: unknown): boolean {
    const grant = this.restoreGrants.get(`${table}\u0000${id}`);
    if (!grant) return false;
    if (kind === "delete") return grant.deleted;
    return (
      kind === "replace" && !grant.deleted && canonicalJson(value) === canonicalJson(grant.value)
    );
  }

  private assertPlain(table: string, value: unknown): void {
    if (!value || typeof value !== "object") return;
    const declared = this.crdtFields.get(table);
    if (!declared) return;
    for (const field of Object.keys(value as Record<string, unknown>)) {
      if (declared.has(field)) {
        throw new ConvexError({
          code: "EMBEDDED_CRDT_WRITE",
          message: `Use ctx.db.${declared.get(field)} intent methods for ${table}.${field}.`,
        });
      }
    }
  }

  private plainValue(table: string, value: unknown): unknown {
    if (value === null || typeof value !== "object" || Array.isArray(value)) return value;
    const fields = this.crdtFields.get(table);
    if (!fields || fields.size === 0) return value;
    const plain = { ...(value as Record<string, unknown>) };
    for (const field of fields.keys()) assignFieldPath(plain, field, DELETE_FIELD);
    return plain;
  }

  private withPreservedRemoteCrdt(table: string, value: unknown, current: unknown): unknown {
    const source =
      current !== null && typeof current === "object"
        ? (current as Record<string, unknown>)
        : undefined;
    const preserved = Object.fromEntries(
      fieldPlacements(this.placements, table).remote.flatMap((field) =>
        source && Object.hasOwn(source, field) ? [[field, source[field]]] : [],
      ),
    );
    return { ...(value as Record<string, unknown>), ...preserved };
  }

  private recordInitialCrdt(table: string, id: string, value: unknown): void {
    if (value === null || typeof value !== "object" || Array.isArray(value)) return;
    const declared = this.crdtFields.get(table);
    if (!declared) return;
    const initial = new Map<string, unknown>();
    for (const [field, kind] of declared) {
      const initialValue = readField(value, field);
      if (
        initialValue !== undefined &&
        canonicalJson(initialValue) !== canonicalJson(emptyCrdtValue(kind))
      ) {
        initial.set(field, initialValue);
      }
    }
    if (initial.size > 0) this.initialCrdt.set(`${table}\u0000${id}`, initial);
  }

  private async tableOf(id: string): Promise<string> {
    for (const table of this.tableNames) {
      if ((this.real as any).normalizeId(table, id) !== null) return table;
    }
    throw new Error("Unable to resolve the table for an unqualified document ID.");
  }

  private assertReplicatedWrite(table: string, value: unknown): void {
    if (typeof value !== "object" || value === null || Array.isArray(value)) return;
    const forbidden = new Set([
      ...fieldPlacements(this.placements, table).remote,
      ...fieldPlacements(this.placements, table).local,
    ]);
    const field = Object.keys(value as Record<string, unknown>).find((name) => forbidden.has(name));
    if (field !== undefined) {
      throw new Error(`Replicated functions cannot write non-replicated field ${table}.${field}.`);
    }
  }

  private async project(table: string, value: unknown): Promise<unknown> {
    if (typeof value !== "object" || value === null) return value;
    const projected = projectWireDoc(this.placements, table, value as Record<string, unknown>);
    const fields = this.crdtFields.get(table);
    if (!fields || fields.size === 0) return projected;
    const id = projected._id;
    if (typeof id !== "string") return projected;
    const declared = [...fields.keys()];
    const disclosed = disclosedFields(this.disclosure, table, declared);
    const overlay = disclosed.length === 0 ? {} : await this.overlay(table, id, disclosed);
    return guardDisclosure(
      table,
      this.withInitialCrdt(table, id, { ...projected, ...overlay }),
      declared,
      disclosed,
    );
  }

  private async overlay(
    table: string,
    id: string,
    fields: string[],
  ): Promise<Record<string, unknown>> {
    const key = `${table}\u0000${id}`;
    const memo = this.materialized.get(key);
    if (memo !== undefined) return memo;
    const [hydrated] = await this.hydrate([{ table, rowId: id, fields }]);
    const values = withEmptyCrdtValues(this.requiredCrdtFields.get(table), hydrated?.values ?? {});
    this.materialized.set(key, values);
    return values;
  }

  private projectQuery(table: string, query: object): object {
    return new Proxy(query, {
      get: (target, property, receiver) => {
        if (property === Symbol.asyncIterator) {
          const project = (value: unknown) => this.project(table, value);
          return async function* () {
            for await (const row of target as AsyncIterable<unknown>) yield await project(row);
          };
        }
        const value = Reflect.get(target, property, receiver);
        if (typeof value !== "function") return value;
        return (...args: unknown[]) => {
          if (property === "withIndex") assertReplicatedIndex(this.placements, table, args[0]);
          const next = value.apply(target, args);
          if (property === "collect" || property === "take") {
            return Promise.resolve(next).then(
              async (rows: unknown[]) =>
                await Promise.all(rows.map((row) => this.project(table, row))),
            );
          }
          if (property === "first" || property === "unique") {
            return Promise.resolve(next).then(async (row) => await this.project(table, row));
          }
          if (property === "paginate") {
            return Promise.resolve(next).then(async (page: { page: unknown[] }) => ({
              ...page,
              page: await Promise.all(page.page.map((row) => this.project(table, row))),
            }));
          }
          return typeof next === "object" && next !== null ? this.projectQuery(table, next) : next;
        };
      },
    });
  }

  private async track(table: string, id: string, plain: boolean): Promise<void> {
    const key = `${table}\u0000${id}`;
    const existing = this.touched.get(key);
    if (existing) {
      if (plain) existing.plain = true;
      return;
    }
    const before = await (this.real as any).get(table, id);
    this.touched.set(key, { table, id, inserted: false, before, plain });
  }

  private trackInserted(table: string, id: string): void {
    const key = `${table}\u0000${id}`;
    if (this.touched.has(key)) return;
    this.touched.set(key, { table, id, inserted: true, before: null, plain: true });
  }
}

function effectReferencesMatch(
  expected: readonly { mutationId: string; ordinal: number }[] | undefined,
  mutationId: string,
  count: number,
): boolean {
  return (
    expected === undefined ||
    (expected.length === count &&
      expected.every(
        (reference, ordinal) =>
          reference.mutationId === mutationId && reference.ordinal === ordinal,
      ))
  );
}

class ScheduleCapture {
  private readonly allocated: string[] = [];

  constructor(
    private readonly real: Scheduler,
    private readonly mutationId: string,
    private readonly expected?: ScheduleRef[],
  ) {}

  writer(): Scheduler {
    return new Proxy(this.real as object, {
      get: (target, property, receiver) => {
        const value = Reflect.get(target, property, receiver);
        if (property === "runAfter" || property === "runAt") {
          return async (...args: unknown[]) => {
            const id = await Reflect.apply(
              value as (...values: unknown[]) => unknown,
              target,
              args,
            );
            this.allocated.push(String(id));
            return id;
          };
        }
        return typeof value === "function" ? value.bind(target) : value;
      },
    }) as Scheduler;
  }

  finish(): void {
    if (!effectReferencesMatch(this.expected, this.mutationId, this.allocated.length)) {
      throw new ConvexError({
        code: "EMBEDDED_SCHEDULE_EFFECT",
        message: "Mutation produced missing, reordered, or unexpected scheduled functions.",
      });
    }
  }

  ids(): string[] {
    return [...this.allocated];
  }

  settled(): Array<{ ordinal: number; id: string }> {
    return this.allocated.map((id, ordinal) => ({ ordinal, id }));
  }
}

class UploadCapture {
  private readonly allocated: string[] = [];

  constructor(
    private readonly real: MutationStorage,
    private readonly mutationId: string,
    private readonly expected?: UploadRef[],
  ) {}

  writer(): MutationStorage {
    return new Proxy(this.real as object, {
      get: (target, property, receiver) => {
        const value = Reflect.get(target, property, receiver);
        if (property === "generateUploadUrl") {
          return async (...args: unknown[]) => {
            const url = await Reflect.apply(
              value as (...values: unknown[]) => unknown,
              target,
              args,
            );
            this.allocated.push(String(url));
            return url;
          };
        }
        return typeof value === "function" ? value.bind(target) : value;
      },
    }) as MutationStorage;
  }

  finish(): void {
    if (!effectReferencesMatch(this.expected, this.mutationId, this.allocated.length)) {
      throw new ConvexError({
        code: "EMBEDDED_UPLOAD_EFFECT",
        message: "Mutation produced missing, reordered, or unexpected upload URLs.",
      });
    }
  }

  urls(): string[] {
    return [...this.allocated];
  }

  settled(): Array<{ ordinal: number; url: string }> {
    return this.allocated.map((url, ordinal) => ({ ordinal, url }));
  }
}

function hostedIntentCtx<DataModel extends GenericDataModel>(
  ctx: GenericMutationCtx<DataModel>,
  projectedDb: GenericDatabaseWriter<DataModel>,
  tableNames: string[],
  placements: EmbeddedSchemaPlacements,
  manifest?: FunctionManifest,
): EmbeddedMutationCtx<DataModel> {
  const reject = (): never => {
    throw new ConvexError({
      code: "EMBEDDED_UNSUPPORTED",
      message:
        "A direct hosted call to a mutation that executes a CRDT intent method fails unless it carries an Embedded-generated effect.",
    });
  };
  const db = Object.assign(projectedDb, {
    count: { add: reject },
    merge: { apply: reject },
    set: { add: reject, delete: reject },
    text: { splice: reject },
  }) as GenericDatabaseWriter<DataModel> & CrdtIntentWriter;
  return {
    ...ctx,
    db,
    runQuery: replicatedMutationQuery(ctx, tableNames, placements, manifest),
    runMutation: replicatedMutationCall(ctx, tableNames, placements, manifest),
  } as EmbeddedMutationCtx<DataModel>;
}

function replicatedMutationQuery(
  ctx: GenericMutationCtx<any>,
  tableNames: string[],
  placements: EmbeddedSchemaPlacements,
  manifest?: FunctionManifest,
): GenericMutationCtx<any>["runQuery"] {
  return (async (reference: FunctionReference<"query">, args: Record<string, unknown>) => {
    if (isEmbeddedComponentReference(reference)) {
      return projectComponentQueryResult(
        placements,
        tableNames,
        reference,
        await ctx.runQuery(reference as never, args as never),
      );
    }
    assertReplicatedReference(manifest, reference as never, "query");
    return await ctx.runQuery(reference as never, args as never);
  }) as GenericMutationCtx<any>["runQuery"];
}

function replicatedMutationCall(
  ctx: GenericMutationCtx<any>,
  tableNames: string[],
  placements: EmbeddedSchemaPlacements,
  manifest?: FunctionManifest,
): GenericMutationCtx<any>["runMutation"] {
  return (async (reference: FunctionReference<"mutation">, args: Record<string, unknown>) => {
    if (!isEmbeddedComponentReference(reference)) {
      assertReplicatedReference(manifest, reference as never, "mutation");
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
    const result = await ctx.runMutation(reference as never, componentArgs as never);
    return path?.endsWith("/rev/create") ||
      path?.endsWith("/rev/retain") ||
      path?.endsWith("/rev/restore")
      ? projectRevision(placements, tableNames, result)
      : result;
  }) as GenericMutationCtx<any>["runMutation"];
}

function projectRevisionExpectation(
  placements: EmbeddedSchemaPlacements,
  tableNames: string[],
  revision: RevisionExpectation,
): RevisionExpectation {
  if (revision.deleted) return revision;
  if (!tableNames.includes(revision.table)) {
    throw new Error(
      `Replicated functions cannot access revisions for non-replicated table ${revision.table}.`,
    );
  }
  return {
    ...revision,
    value: projectWireDoc(placements, revision.table, revision.value ?? {}),
  };
}

class EffectCursor {
  private index = 0;
  private initialized = 0;
  private readonly initializerEffects: CrdtEffect[];
  private readonly intentEffects: CrdtEffect[];
  private readonly rowBindings = new Map<string, string>();
  private readonly boundRows = new Set<string>();
  private readonly operated = new Set<string>();

  constructor(
    private readonly capture: WriteCapture,
    private readonly effects: CrdtEffect[],
    private readonly crdtFields: Map<string, Map<string, CrdtKind>>,
  ) {
    const boundary = effects.findIndex((effect) => !isInitializeEffect(effect));
    const split = boundary === -1 ? effects.length : boundary;
    this.initializerEffects = effects.slice(0, split);
    this.intentEffects = effects.slice(split);
    if (this.intentEffects.some(isInitializeEffect)) {
      throw new ConvexError({
        code: "EMBEDDED_CRDT_EFFECT",
        message: "CRDT seed initializers must precede every operation effect.",
      });
    }
  }

  all(): CrdtEffect[] {
    return this.effects.map((effect) => this.hosted(effect));
  }

  async initializers(
    values: Array<{ table: string; rowId: string; field: string; value: unknown }>,
  ): Promise<void> {
    const pending = new Map<string, Array<{ rowId: string; fields: Map<string, unknown> }>>();
    for (const value of values) {
      if (this.operated.has(`${value.table}\u0000${value.rowId}\u0000${value.field}`)) continue;
      const rows = pending.get(value.table) ?? [];
      const row = rows.find((entry) => entry.rowId === value.rowId) ?? {
        rowId: value.rowId,
        fields: new Map<string, unknown>(),
      };
      if (!rows.includes(row)) rows.push(row);
      row.fields.set(value.field, value.value);
      pending.set(value.table, rows);
    }
    for (const effect of this.initializerEffects) {
      const rows = pending.get(effect.table) ?? [];
      const bound = this.rowBindings.get(effect.rowId);
      const row = bound === undefined ? rows[0] : rows.find((entry) => entry.rowId === bound);
      const kind = this.crdtFields.get(effect.table)?.get(effect.field);
      if (
        !row ||
        !kind ||
        !row.fields.has(effect.field) ||
        effect.kind !== kind ||
        effect.actorId !== SEED_ACTOR ||
        canonicalJson((effect.intent as { value: unknown }).value) !==
          canonicalJson(row.fields.get(effect.field)) ||
        !this.bindRow(effect, effect.table, row.rowId)
      ) {
        throw new ConvexError({
          code: "EMBEDDED_CRDT_EFFECT",
          message: "CRDT initializer does not match its logical insert value.",
        });
      }
      row.fields.delete(effect.field);
      if (row.fields.size === 0) rows.splice(rows.indexOf(row), 1);
      this.initialized += 1;
      await this.capture.writeCrdt(this.hosted(effect));
    }
    for (const rows of pending.values()) {
      if (rows.length > 0) {
        throw new ConvexError({
          code: "EMBEDDED_CRDT_EFFECT",
          message: "A collaborative insert carried no CRDT initializer for one of its fields.",
        });
      }
    }
  }

  finish(): void {
    if (
      this.index !== this.intentEffects.length ||
      this.initialized !== this.initializerEffects.length
    ) {
      throw new ConvexError({
        code: "EMBEDDED_CRDT_EFFECT",
        message: "Mutation did not consume every carried CRDT effect.",
      });
    }
  }

  private hosted(effect: CrdtEffect): CrdtEffect {
    const rowId = this.rowBindings.get(effect.rowId);
    return rowId === undefined ? effect : { ...effect, rowId };
  }

  private bindRow(effect: CrdtEffect, table: string, hostedRowId: string): boolean {
    if (effect.rowId === hostedRowId) return true;
    const bound = this.rowBindings.get(effect.rowId);
    if (bound !== undefined) return bound === hostedRowId;
    if (this.boundRows.has(hostedRowId)) return false;
    if (!this.capture.inserted(table, hostedRowId)) return false;
    if ((this.capture.db as any).normalizeId(table, effect.rowId) !== null) return false;
    this.rowBindings.set(effect.rowId, hostedRowId);
    this.boundRows.add(hostedRowId);
    return true;
  }

  private async consume(
    kind: CrdtKind,
    table: string,
    id: string,
    field: string,
    intent: CrdtEffect["intent"],
    seed?: unknown,
  ): Promise<void> {
    const effect = this.intentEffects[this.index++];
    if (
      !effect ||
      effect.kind !== kind ||
      effect.table !== table ||
      effect.field !== field ||
      !this.bindRow(effect, table, id)
    ) {
      throw new ConvexError({
        code: "EMBEDDED_CRDT_EFFECT",
        message: "Missing, reordered, or mismatched CRDT effect.",
      });
    }
    const carried = effect.intent as { seed?: unknown };
    const authorized =
      carried.seed === undefined || seed === undefined
        ? intent
        : { ...intent, seed: seed as never };
    if (canonicalJson(effect.intent) !== canonicalJson(authorized)) {
      throw new ConvexError({
        code: "EMBEDDED_CRDT_EFFECT",
        message: "CRDT effect intent does not match the application-authorized operation.",
      });
    }
    if (
      effect.effectId.length === 0 ||
      effect.payload.byteLength === 0 ||
      effect.hash !== (await bytesHash(effect.payload))
    ) {
      throw new ConvexError({
        code: "EMBEDDED_CRDT_EFFECT",
        message: "CRDT effect identity or causal bytes are invalid.",
      });
    }
    this.operated.add(`${table}\u0000${id}\u0000${field}`);
    await this.capture.writeCrdt(this.hosted(effect));
  }

  private async current(table: string, id: string): Promise<Record<string, unknown> | null> {
    return (await (this.capture.db as any).get(table, id)) as Record<string, unknown> | null;
  }

  writer(): GenericDatabaseWriter<any> & CrdtIntentWriter {
    return Object.assign(this.capture.db, {
      count: {
        add: async (table: string, id: string, field: string, delta: number) => {
          assertIntentField(table, field, "count", this.crdtFields.get(table)?.get(field));
          assertFiniteDelta(table, field, delta);
          const row = await this.current(table, id);
          const decision = validateCountAdd(table, id, field, row, delta);
          if (!decision.consume) return;
          await this.consume(
            "count",
            table,
            id,
            field,
            { op: "add", delta },
            fieldValue(row, field) ?? 0,
          );
        },
      },
      merge: {
        apply: async (
          table: string,
          id: string,
          field: string,
          change: { update: ArrayBuffer },
        ) => {
          const kind = this.crdtFields.get(table)?.get(field);
          if (kind === undefined)
            throw new Error(`${table}.${field} is not an embedded CRDT field`);
          if (!(await this.current(table, id))) {
            throw new Error(`merge.apply: document not found: ${id}`);
          }
          const effect = this.intentEffects[this.index];
          if (effect === undefined || !bytesEqual(effect.payload, change.update)) {
            throw new ConvexError({
              code: "EMBEDDED_CRDT_EFFECT",
              message: "Update bytes do not match the carried CRDT effect.",
            });
          }
          await this.consume(kind, table, id, field, {
            op: "apply",
            updateHash: await bytesHash(change.update),
          });
        },
      },
      set: {
        add: async (table: string, id: string, field: string, value: unknown) => {
          assertIntentField(table, field, "set", this.crdtFields.get(table)?.get(field));
          const members = validateSetField(
            "set.add",
            table,
            id,
            field,
            await this.current(table, id),
          );
          await this.consume("set", table, id, field, { op: "add", value }, members);
        },
        delete: async (table: string, id: string, field: string, value: unknown) => {
          assertIntentField(table, field, "set", this.crdtFields.get(table)?.get(field));
          const members = validateSetField(
            "set.delete",
            table,
            id,
            field,
            await this.current(table, id),
          );
          await this.consume("set", table, id, field, { op: "delete", value }, members);
        },
      },
      text: {
        splice: async (
          table: string,
          id: string,
          field: string,
          change: { delete: number; index: number; insert: string; base?: string },
        ) => {
          assertIntentField(table, field, "text", this.crdtFields.get(table)?.get(field));
          const source = validateTextSplice(
            table,
            id,
            field,
            await this.current(table, id),
            change,
          );
          await assertTextBase(table, field, source, change.base);
          await this.consume(
            "text",
            table,
            id,
            field,
            { op: "splice", ...textSpliceIntent(source, change) },
            source,
          );
        },
      },
    });
  }
}

function isInitializeEffect(effect: CrdtEffect): boolean {
  return effect.intent.op === "initialize";
}

function bytesEqual(left: ArrayBuffer, right: ArrayBuffer): boolean {
  const a = new Uint8Array(left);
  const b = new Uint8Array(right);
  if (a.byteLength !== b.byteLength) return false;
  for (let index = 0; index < a.byteLength; index += 1) {
    if (a[index] !== b[index]) return false;
  }
  return true;
}

async function inspectWitnesses(
  ctx: GenericMutationCtx<any>,
  tableNames: string[],
  crdtFields: Map<string, Map<string, CrdtKind>>,
  witnesses: ReadWitness[],
  placements: EmbeddedSchemaPlacements,
  disclosure?: QueryCrdtDisclosure,
): Promise<{
  conflict: boolean;
  conflicts: Array<{ table: string; rowId: string }>;
  /** What the first conflicting witness saw against what the deployment holds, for the settlement. */
  reason?: string;
  crdt: Array<{
    table: string;
    rowId: string;
    field: string;
    epoch: number;
    cursor?: string;
    genesis: boolean;
  }>;
  unsupported: boolean;
  verifiedPoints: Array<{ table: string; rowId: string }>;
}> {
  const points = witnesses.filter(
    (witness): witness is Extract<ReadWitness, { kind: "point" }> => witness.kind === "point",
  );
  if (points.length > MAX_TRACKED_ROWS) {
    throw new ConvexError({
      code: "EMBEDDED_READ_WITNESS",
      message: `A mutation may carry at most ${MAX_TRACKED_ROWS} point witnesses.`,
    });
  }
  const conflicts: Array<{ table: string; rowId: string }> = [];
  let conflict = false;
  let reason: string | undefined;
  const crdt: Array<{
    table: string;
    rowId: string;
    field: string;
    epoch: number;
    cursor?: string;
    genesis: boolean;
  }> = [];
  const verifiedPoints: Array<{ table: string; rowId: string }> = [];
  for (const witness of points) {
    if (
      !tableNames.includes(witness.table) ||
      (ctx.db as any).normalizeId(witness.table, witness.rowId) === null
    ) {
      throw new ConvexError({
        code: "EMBEDDED_READ_WITNESS",
        message: "Point witness contains an invalid app-row address.",
      });
    }
    const serverCurrent = await (ctx.db as any).get(witness.table, witness.rowId);
    const current =
      serverCurrent === null ? null : projectWireDoc(placements, witness.table, serverCurrent);
    const currentHash = await hashDocument(current, crdtFields.get(witness.table)?.keys());
    if (witness.plainHash !== currentHash) {
      conflict = true;
      conflicts.push({ table: witness.table, rowId: witness.rowId });
      reason ??= boundedRejectionReason(
        `${witness.table}/${witness.rowId}: the mutation read plain hash ${witness.plainHash} but the deployment holds ${currentHash}: ${JSON.stringify(current)}`,
      );
    } else {
      verifiedPoints.push({ table: witness.table, rowId: witness.rowId });
    }
    // A field the handler cannot read cannot have shaped the mutation, so its witness is not
    // verified: verifying one means reading the field's newest effects, which contends with
    // every concurrent write to that field.
    const disclosed = new Set(
      disclosedFields(disclosure, witness.table, [
        ...(crdtFields.get(witness.table)?.keys() ?? []),
      ]),
    );
    for (const field of witness.crdt) {
      if (crdtFields.get(witness.table)?.has(field.field) !== true) {
        throw new ConvexError({
          code: "EMBEDDED_READ_WITNESS",
          message: "Point witness addresses an undeclared CRDT field.",
        });
      }
      if (!disclosed.has(field.field)) continue;
      crdt.push({
        table: witness.table,
        rowId: witness.rowId,
        ...field,
        genesis: field.epoch === 0 && field.cursor === undefined,
      });
    }
  }
  if (crdt.length > MAX_CRDT_WITNESSES) {
    throw new ConvexError({
      code: "EMBEDDED_READ_WITNESS",
      message: `A mutation may carry at most ${MAX_CRDT_WITNESSES} CRDT read witnesses; this one carries ${crdt.length}. Read fewer collaborative fields per mutation, or split it into several mutations.`,
    });
  }
  const ranges = witnesses.filter(
    (witness): witness is Extract<ReadWitness, { kind: "range" }> => witness.kind === "range",
  );
  if (ranges.length > MAX_TRACKED_RANGES) {
    throw new ConvexError({
      code: "EMBEDDED_READ_WITNESS",
      message: `A mutation may carry at most ${MAX_TRACKED_RANGES} range witnesses.`,
    });
  }
  let budget = MAX_TRACKED_SCAN - points.length;
  let unsupported = false;
  for (const witness of ranges) {
    if (
      !tableNames.includes(witness.table) ||
      witness.index === undefined ||
      !placements.indexes[witness.table]?.replicated.includes(witness.index)
    ) {
      unsupported = true;
      continue;
    }
    try {
      const limit = witness.limit ?? MAX_TRACKED_ROWS + 1;
      if (!Number.isSafeInteger(limit) || limit < 0 || limit > MAX_TRACKED_ROWS) {
        unsupported = true;
        continue;
      }
      if (limit > budget) {
        unsupported = true;
        continue;
      }
      const rows = await (ctx.db as any)
        .query(witness.table)
        .withIndex(witness.index, (builder: any) => {
          let range = builder;
          for (const equality of witness.equality) {
            range = range.eq(
              equality.field,
              equality.commitTs === true ? ctx.db.vars.commitTs : equality.value,
            );
          }
          if (witness.lower) {
            range = witness.lower.inclusive
              ? range.gte(
                  witness.lower.field,
                  witness.lower.commitTs === true ? ctx.db.vars.commitTs : witness.lower.value,
                )
              : range.gt(
                  witness.lower.field,
                  witness.lower.commitTs === true ? ctx.db.vars.commitTs : witness.lower.value,
                );
          }
          if (witness.upper) {
            range = witness.upper.inclusive
              ? range.lte(
                  witness.upper.field,
                  witness.upper.commitTs === true ? ctx.db.vars.commitTs : witness.upper.value,
                )
              : range.lt(
                  witness.upper.field,
                  witness.upper.commitTs === true ? ctx.db.vars.commitTs : witness.upper.value,
                );
          }
          return range;
        })
        .order(witness.order)
        .take(limit);
      budget -= rows.length;
      if (rows.length > MAX_TRACKED_ROWS) {
        unsupported = true;
      } else {
        const members = await Promise.all(
          rows.map(async (row: any) => {
            const wire = projectWireDoc(placements, witness.table, row);
            return {
              id: wire._id,
              hash: await hashDocument(wire, crdtFields.get(witness.table)?.keys()),
            };
          }),
        );
        if ((await hashValue(members)) !== witness.membersHash) {
          conflict = true;
          conflicts.push(...members.map(({ id }) => ({ table: witness.table, rowId: id })));
        }
      }
    } catch {
      unsupported = true;
    }
  }
  return {
    conflict,
    conflicts,
    ...(reason === undefined ? {} : { reason }),
    crdt,
    unsupported,
    verifiedPoints,
  };
}

function readField(value: unknown, path: string): unknown {
  let current = value;
  for (const segment of path.split(".")) {
    if (current === null || typeof current !== "object") return undefined;
    current = (current as Record<string, unknown>)[segment];
  }
  return current;
}

const DELETE_FIELD = Symbol("delete field");

function assignFieldPath(value: Record<string, unknown>, path: string, written: unknown): void {
  const parts = path.split(".");
  const last = parts.pop();
  if (!last) return;
  let current: Record<string, unknown> = value;
  for (const part of parts) {
    const child = current[part];
    if (written === DELETE_FIELD) {
      if (child === null || typeof child !== "object" || Array.isArray(child)) return;
      current = child as Record<string, unknown>;
    } else {
      const next =
        child === null || typeof child !== "object" || Array.isArray(child)
          ? {}
          : { ...(child as Record<string, unknown>) };
      current[part] = next;
      current = next;
    }
  }
  if (written === DELETE_FIELD) delete current[last];
  else current[last] = written;
}

function assertExpectedInserts(
  mutationId: string,
  expected: InsertRef[],
  actual: Array<{ ordinal: number; table: string; id: string }>,
): void {
  if (
    expected.length !== actual.length ||
    expected.some(
      (insert, index) =>
        insert.mutationId !== mutationId ||
        insert.ordinal !== index ||
        insert.table !== actual[index]?.table,
    )
  ) {
    throw new ConvexError({
      code: "EMBEDDED_INSERT_REF",
      message: "Carried insert references do not match authoritative insert order.",
    });
  }
}

async function identityAttributeOf(
  ctx: Pick<GenericQueryCtx<any>, "auth">,
): Promise<string | null> {
  const identity = await ctx.auth.getUserIdentity();
  return identity ? await hashValue(identity.tokenIdentifier) : null;
}

function normalizeRuntime(runtime: {
  schemaHash: string;
  moduleGraphHash: string;
  contractId: string;
}): { schemaHash: string; moduleGraphHash: string; contractId: WireContractId } {
  if (isWireContractId(runtime.contractId)) {
    return {
      schemaHash: runtime.schemaHash,
      moduleGraphHash: runtime.moduleGraphHash,
      contractId: runtime.contractId,
    };
  }
  throw new ConvexError({
    code: EMBEDDED_PROTOCOL_MISMATCH,
    expected: [CURRENT_WIRE_CONTRACT_ID],
    message: "Embedded wire contract is not supported.",
    received: runtime.contractId,
  });
}

function replayFailure(
  code: "EMBEDDED_CONFLICT" | "EMBEDDED_REJECTED" | "EMBEDDED_REBASE" | "EMBEDDED_DIVERGENCE",
  changes: Array<{ table: string; rowId: string }>,
  reason?: string,
): ConvexError<{
  kind: string;
  code: string;
  message: string;
  targets: Array<{ table: string; rowId: string }>;
}> {
  return new ConvexError({
    kind: "embeddedReplayFailure",
    code,
    message: replayFailureMessage(code),
    targets: changes.map(({ table, rowId }) => ({ table, rowId })),
    ...(reason === undefined ? {} : { reason }),
  });
}

type ReplayFailureCode =
  | "EMBEDDED_CONFLICT"
  | "EMBEDDED_REJECTED"
  | "EMBEDDED_REBASE"
  | "EMBEDDED_DIVERGENCE";

function embeddedFailure(error: unknown): {
  code: ReplayFailureCode;
  targets: Array<{ table: string; rowId: string }>;
  reason?: string;
} | null {
  const data = convexErrorData(error);
  if (data?.kind !== "embeddedReplayFailure") return null;
  return replayFailureData(data);
}

function componentFailure(error: unknown): {
  code: ReplayFailureCode;
  targets: Array<{ table: string; rowId: string }>;
  reason?: string;
} | null {
  const data = convexErrorData(error);
  return data === null ? null : replayFailureData(data);
}

function convexErrorData(error: unknown): Record<string, unknown> | null {
  if (!(error instanceof ConvexError)) return null;
  return error.data !== null && typeof error.data === "object" && !Array.isArray(error.data)
    ? (error.data as Record<string, unknown>)
    : null;
}

function replayFailureData(data: Record<string, unknown>): {
  code: ReplayFailureCode;
  targets: Array<{ table: string; rowId: string }>;
  reason?: string;
} | null {
  const code = data.code;
  if (
    code !== "EMBEDDED_CONFLICT" &&
    code !== "EMBEDDED_REJECTED" &&
    code !== "EMBEDDED_REBASE" &&
    code !== "EMBEDDED_DIVERGENCE"
  ) {
    return null;
  }
  const targets = Array.isArray(data.targets)
    ? data.targets.flatMap((target) => {
        if (target === null || typeof target !== "object" || Array.isArray(target)) return [];
        const { table, rowId } = target as Record<string, unknown>;
        return typeof table === "string" && typeof rowId === "string" ? [{ table, rowId }] : [];
      })
    : [];
  return { code, targets, ...(typeof data.reason === "string" ? { reason: data.reason } : {}) };
}

function isEmbeddedReplayResult(
  value: unknown,
): value is { kind: "embeddedReplay"; settlement: Settlement } {
  return (
    value !== null &&
    typeof value === "object" &&
    !Array.isArray(value) &&
    (value as Record<string, unknown>).kind === "embeddedReplay" &&
    typeof (value as Record<string, unknown>).settlement === "object"
  );
}

function uniqueTargets(
  targets: Array<{ table: string; rowId: string }>,
): Array<{ table: string; rowId: string }> {
  const unique = new Map<string, { table: string; rowId: string }>();
  for (const target of targets) unique.set(`${target.table}\u0000${target.rowId}`, target);
  return Array.from(unique.values());
}

async function authoritativeChanges(
  ctx: GenericMutationCtx<any>,
  targets: Array<{ table: string; rowId: string }>,
  tableNames: string[],
  crdtFields: Map<string, Map<string, CrdtKind>>,
  placements: EmbeddedSchemaPlacements,
) {
  if (targets.length > MAX_TRACKED_ROWS) {
    throw new Error(`Embedded failure settlement accepts at most ${MAX_TRACKED_ROWS} targets.`);
  }
  const allowed = new Set(tableNames);
  const changes: Array<
    | { op: "put"; table: string; rowId: string; fields: unknown; contentHash: string }
    | { op: "del"; table: string; rowId: string; contentHash: string }
  > = [];
  for (const { table, rowId } of targets) {
    if (!allowed.has(table)) throw new Error(`Unknown Embedded table ${table}.`);
    const normalized = (ctx.db as any).normalizeId(table, rowId);
    if (normalized === null) throw new Error(`Invalid Embedded row ID for ${table}.`);
    const row = await (ctx.db as any).get(table, normalized);
    if (row === null) {
      changes.push({ op: "del", table, rowId, contentHash: await hashValue(null) });
    } else {
      const wire = projectWireDoc(placements, table, row);
      changes.push({
        op: "put",
        table,
        rowId,
        fields: wire,
        contentHash: await hashDocument(wire, crdtFields.get(table)?.keys()),
      });
    }
  }
  return changes;
}

/** The settlement a duplicate commit carried, when `error` is one. */
function duplicateSettlement(error: unknown): Settlement | null {
  const failure = error instanceof ConvexError ? (error.data as Record<string, unknown>) : null;
  const nested =
    failure === null && error instanceof Error && error.cause instanceof ConvexError
      ? (error.cause.data as Record<string, unknown>)
      : null;
  const data = failure ?? nested;
  if (data === null || data.code !== "EMBEDDED_DUPLICATE") return null;
  return data.settlement as Settlement;
}

async function refreshAppliedSettlement(
  ctx: GenericMutationCtx<any>,
  settlement: Settlement,
  tableNames: string[],
  crdtFields: Map<string, Map<string, CrdtKind>>,
  placements: EmbeddedSchemaPlacements,
): Promise<Settlement> {
  if (settlement.outcome !== "applied") {
    return settlement;
  }
  const originalTargets = new Set(
    settlement.authoritative.map(({ table, rowId }) => `${table}\u0000${rowId}`),
  );
  const targets = uniqueTargets(
    [...settlement.authoritative, ...settlement.crdt].map(({ table, rowId }) => ({ table, rowId })),
  );
  if (targets.length === 0) return settlement;
  const current = await authoritativeChanges(ctx, targets, tableNames, crdtFields, placements);
  return {
    ...settlement,
    authoritative: current
      .filter(
        (change) =>
          change.op === "del" || originalTargets.has(`${change.table}\u0000${change.rowId}`),
      )
      .map(authoritativeChange),
  };
}

async function divergentRevisionCandidates(
  candidates: RevisionCandidate[],
  authoritative: Awaited<ReturnType<typeof authoritativeChanges>>,
  crdtFields: Map<string, Map<string, CrdtKind>>,
): Promise<RevisionCandidate[]> {
  const current = new Map(
    authoritative.map((change) => [`${change.table}\u0000${change.rowId}`, change]),
  );
  const divergent: RevisionCandidate[] = [];
  for (const candidate of candidates) {
    const change = current.get(`${candidate.table}\u0000${candidate.rowId}`);
    if (candidate.content === "deleted") {
      if (change?.op !== "del") divergent.push(candidate);
      continue;
    }
    if (
      change?.op !== "put" ||
      (await hashDocument(candidate.value, crdtFields.get(candidate.table)?.keys())) !==
        change.contentHash
    ) {
      divergent.push(candidate);
    }
  }
  return divergent;
}

function replayFailureMessage(
  code: "EMBEDDED_CONFLICT" | "EMBEDDED_REJECTED" | "EMBEDDED_REBASE" | "EMBEDDED_DIVERGENCE",
): string {
  if (code === "EMBEDDED_CONFLICT") {
    return "An authoritative plain read changed after the local mutation ran.";
  }
  if (code === "EMBEDDED_REBASE") {
    return "An authoritative CRDT dependency advanced after the local mutation ran.";
  }
  if (code === "EMBEDDED_DIVERGENCE") {
    return "The authoritative mutation result diverged from the local mutation result.";
  }
  return "The authoritative mutation rejected the optimistic local write.";
}
