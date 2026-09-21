import { assertReplicaId } from "../component/settlement";
import type { EmbeddedQueryBuilder } from "./query";
import {
  componentPath,
  ProjectedQuery,
  ProjectedTable,
  referencePath,
  row,
  locate,
  type HostedReader,
  type Projection,
} from "./hosted";
import type { ComponentApi } from "../component/_generated/component";
import type {
  ActionBuilder,
  ArgsArrayForOptionalValidator,
  ArgsArrayToObject,
  DefaultArgsForOptionalValidator,
  GenericDataModel,
  GenericDatabaseWriter,
  GenericDocument,
  IndexRange,
  IndexRangeBuilder,
  GenericActionCtx,
  GenericMutationCtx,
  GenericQueryCtx,
  FunctionReference,
  FunctionVisibility,
  MutationBuilder,
  DocumentByName,
  PaginationOptions,
  QueryBuilder,
  RegisteredAction,
  RegisteredMutation,
  RegisteredQuery,
  ReturnValueForOptionalValidator,
  Scheduler,
  TableNamesInDataModel,
} from "convex/server";
import {
  actionGeneric,
  internalActionGeneric,
  internalMutationGeneric,
  internalQueryGeneric,
  makeFunctionReference,
  mutationGeneric,
  paginationOptsValidator,
  queryGeneric,
} from "convex/server";
import type { GenericId } from "convex/values";
import { asObjectValidator, ConvexError, v, type Value } from "convex/values";
import type { GenericValidator, Infer, PropertyValidators } from "convex/values";
import { docField, type DocFieldCapability } from "../schema/document";
import {
  revisionOriginValidator,
  revisionPageValidator,
  revisionStatusValidator,
  revisionValidator,
  type EmbeddedRevision,
} from "../contract/revision";

import {
  assertFiniteDelta,
  assertIntentField,
  assertTextBase,
  emptyMergeValue,
  fieldValue,
  textSpliceIntent,
  validateCountAdd,
  validateSetField,
  validateTextSplice,
  withEmptyMergeValues,
} from "../schema/field";
import { bytesHash, canonicalJson, hashDocument, hashValue } from "../lib/hash";
import { validatorIdReferences, validatorIdValues } from "../schema/id";
import { disclosedFields, guardDisclosure, checkedDisclosure } from "../schema/disclosure";
import {
  EMBEDDED_PROTOCOL_MISMATCH,
  CURRENT_WIRE_CONTRACT_ID,
  currentRuntime,
  selectWireContractId,
} from "../contract/wire";
import { withEntropy } from "../lib/entropy";
import { record } from "../lib/record";
import {
  authoritativeChange,
  mergeCheckpointManifestValidator,
  mergeEffectValidator,
  insertRefValidator,
  pointReadWitnessValidator,
  readBoundValidator,
  pullChangeValidator,
  pullMergeValidator,
  resultRowValidator,
  revisionCheckpointValidator,
  failureSettlementInputValidator,
  settlementValidator,
} from "../component/model";
import {
  analyzeEmbeddedSchema,
  embeddedSchemaMeta,
  fieldPlacements,
  projectWireDoc,
  assertReplicatedTable,
  type EmbeddedSchemaDefinition,
  type EmbeddedSchemaPlacements,
  type ReplicatedDataModel,
  type ServerDataModel,
} from "../schema/define";
import { canonicalResult } from "../contract/result";
import {
  assertReplicatedReference,
  assertReplicatedTarget,
  buildQueryBuilder,
  completeQueryRows,
  replicatedMergeRow,
  schemaMergeFields,
  invokeQueryCapture,
  mutationCall,
  projectComponentQueryResult,
  queryCall,
  projectRevision,
  type FunctionManifest,
  type QueryMergeDisclosure,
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
const MAX_MERGE_WITNESSES = 8_192;
/** The argument a replicated mutation's replay envelope travels under; reserved from applications. */
const REPLAY_FIELD = "embeddedReplay";
const SEED_ACTOR = "73656564000000000000000000000001";

type EmbeddedComponent = ComponentApi<string | undefined>;
type MergeKind = "text" | "count" | "doc" | "set";

type MergeEffect = Infer<typeof mergeEffectValidator>;

type RevisionCheckpoint = {
  ordinal: number;
  operation: "create" | "retain";
  table: string;
  rowId: string;
  snapshots: Array<{
    field: string;
    kind: MergeKind;
    bytes: ArrayBuffer;
    hash: string;
  }>;
};

type ReplayRequest = Infer<typeof replayRequestValidator>;

type RevisionCandidate =
  | { content: "value"; table: string; rowId: string; value: unknown }
  | { content: "deleted"; table: string; rowId: string };

type InsertRef = { mutationId: string; ordinal: number; table: string };
type ScheduleRef = { mutationId: string; ordinal: number };
type UploadRef = { mutationId: string; ordinal: number };
type MutationStorage = GenericMutationCtx<GenericDataModel>["storage"];

type ReadWitness =
  | {
      kind: "point";
      table: string;
      rowId: string;
      plainHash: string;
      merge: Array<{
        field: string;
        epoch: number;
        cursor?: string;
      }>;
    }
  | {
      kind: "range";
      table: string;
      index: string;
      equality: Array<{ field: string; value: Value; commitTs?: true }>;
      limit?: number;
      lower?: { field: string; value: Value; inclusive: boolean; commitTs?: true };
      upper?: { field: string; value: Value; inclusive: boolean; commitTs?: true };
      order: "asc" | "desc";
      membersHash: string;
    };

const REJECTION_REASON_MAX = 512;

type Settlement = Infer<typeof settlementValidator>;
type FailureSettlementInput = Infer<typeof failureSettlementInputValidator>;

type MergeIntentWriter = {
  field: {
    merge(table: string, id: string, field: string, change: { update: ArrayBuffer }): Promise<void>;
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
  db: GenericDatabaseWriter<DataModel> & MergeIntentWriter;
};

type EmbeddedMutationBuilder<
  DataModel extends GenericDataModel,
  Visibility extends "public" | "internal",
> = (<
  ArgsValidator extends PropertyValidators | void | GenericValidator,
  ReturnsValidator extends PropertyValidators | GenericValidator | void,
  ReturnValue extends ReturnValueForOptionalValidator<ReturnsValidator> = any,
  OneOrZeroArgs extends ArgsArrayForOptionalValidator<ArgsValidator> =
    DefaultArgsForOptionalValidator<ArgsValidator>,
>(func: {
  args?: ArgsValidator;
  returns?: ReturnsValidator;
  /**
   * The merge fields this mutation reads, per table. A field left out is neither materialized on
   * the deployment nor readable by the handler, and its read witness is not verified on push:
   * the handler could not have depended on it. Every declared field still replicates. Omit it to
   * read every declared field.
   */
  merge?: QueryMergeDisclosure;
  handler: (ctx: EmbeddedMutationCtx<DataModel>, ...args: OneOrZeroArgs) => ReturnValue;
}) => RegisteredMutation<Visibility, ArgsArrayToObject<OneOrZeroArgs>, ReturnValue>) &
  MutationBuilder<DataModel, Visibility>;

type RemoteMutationBuilder<
  DataModel extends GenericDataModel,
  Visibility extends "public" | "internal",
> = (<
  ArgsValidator extends PropertyValidators | void | GenericValidator,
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
  ArgsValidator extends PropertyValidators | void | GenericValidator,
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
    /**
     * The two functions that serve one collaborative document field, ready to export from a
     * module: the capability query an open handle holds live, named after the field, and the
     * mutation that applies the handle's updates, named `<field>Apply`. `authorize` runs for
     * both, against the row's plain columns, and throws to refuse.
     *
     * @example
     * ```ts
     * export const { body, bodyApply } = replicated.doc("documents", "body", {
     *   authorize: async (ctx, id) => {
     *     if (!(await ctx.db.get(id))) throw new Error("Document not found.");
     *   },
     * });
     * ```
     */
    doc: <
      Table extends TableNamesInDataModel<ReplicatedDataModel<Schema>>,
      Field extends string & keyof DocumentByName<ReplicatedDataModel<Schema>, Table>,
    >(
      table: Table,
      field: Field,
      options: {
        authorize: DocAuthorize<ReplicatedDataModel<Schema>, Table>;
      },
    ) => EmbeddedDocFunctions<ReplicatedDataModel<Schema>, Table, Field>;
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
  /**
   * The revision functions of one replicated table, ready to export from a module: `create`
   * retains the row as it stands, `get` and `list` read what is retained, `restore` writes a
   * retained revision back over the row, and `remove` deletes one.
   *
   * @example
   * ```ts
   * export const { create, get, list, restore, remove } = revisions("documents");
   * ```
   */
  revisions: <Table extends TableNamesInDataModel<ServerDataModel<Schema>>>(
    table: Table,
  ) => EmbeddedRevisions<ServerDataModel<Schema>, Table>;
};

type DocAuthorize<
  DataModel extends GenericDataModel,
  Table extends TableNamesInDataModel<DataModel>,
> = (ctx: GenericQueryCtx<DataModel>, id: GenericId<Table>) => Promise<unknown> | unknown;

type EmbeddedDocFunctions<
  DataModel extends GenericDataModel,
  Table extends TableNamesInDataModel<DataModel>,
  Field extends string & keyof DocumentByName<DataModel, Table>,
> = {
  [K in Field]: RegisteredQuery<
    "public",
    { id: GenericId<Table> },
    Promise<DocFieldCapability<DocumentByName<DataModel, Table>[Field]>>
  >;
} & {
  [K in `${Field}Apply`]: RegisteredMutation<
    "public",
    { id: GenericId<Table>; update: ArrayBuffer },
    Promise<null>
  >;
};

type EmbeddedRevisions<
  DataModel extends GenericDataModel,
  Table extends TableNamesInDataModel<DataModel>,
> = {
  create: RegisteredMutation<"public", { id: GenericId<Table> }, Promise<EmbeddedRevision>>;
  get: RegisteredQuery<
    "public",
    { id: GenericId<Table>; revId: string },
    Promise<EmbeddedRevision | null>
  >;
  list: RegisteredQuery<
    "public",
    {
      where?: {
        id?: GenericId<Table>;
        origin?: EmbeddedRevision["origin"];
        status?: EmbeddedRevision["status"];
        createdBefore?: number;
      };
      paginationOpts: PaginationOptions;
    },
    Promise<Infer<typeof revisionPageValidator>>
  >;
  restore: RegisteredMutation<
    "public",
    { id: GenericId<Table>; revId: string },
    Promise<EmbeddedRevision>
  >;
  remove: RegisteredMutation<
    "public",
    { id: GenericId<Table>; revId: string; numItems: number },
    Promise<{ deleted: number; isDone: boolean }>
  >;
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
  const placements = embeddedSchemaMeta(options.schema);
  const tableNames = placements.replicatedTables;
  const mergeFields = schemaMergeFields(options.schema);
  const requiredMergeFields = schemaMergeFields(options.schema, true);
  const analysis = analyzeEmbeddedSchema(options.schema);
  const storageIdPaths = new Map(
    Object.entries(analysis.storageIdPaths).map(([table, paths]) => [
      table,
      compileStorageIdPaths(paths),
    ]),
  );

  const query = buildQueryBuilder<Replicated, "public">(
    queryGeneric,
    options.component,
    tableNames,
    mergeFields,
    requiredMergeFields,
    placements,
    options.manifest,
  );
  const mutation = buildMutationBuilder<Replicated, "public">(
    mutationGeneric,
    options.component,
    tableNames,
    mergeFields,
    requiredMergeFields,
    storageIdPaths,
    placements,
    options.manifest,
  );
  return {
    replicated: {
      query,
      mutation,
      // Computed keys carry no name into the type; the mapped type over `Field` is stamped once.
      doc: <
        Table extends TableNamesInDataModel<Replicated>,
        Field extends string & keyof DocumentByName<Replicated, Table>,
      >(
        table: Table,
        field: Field,
        { authorize }: { authorize: DocAuthorize<Replicated, Table> },
      ): EmbeddedDocFunctions<Replicated, Table, Field> =>
        ({
          [field]: query({
            merge: { [table]: [] },
            args: { id: v.id(table) },
            returns: v.object({
              field: v.string(),
              kind: v.literal("docField"),
              rowId: v.string(),
              table: v.string(),
            }),
            handler: async (ctx, args) => {
              await authorize(ctx, args.id);
              return docField(table, args.id, field);
            },
          }),
          [`${field}Apply`]: mutation({
            merge: { [table]: [] },
            args: { id: v.id(table), update: v.bytes() },
            returns: v.null(),
            handler: async (ctx, args) => {
              await authorize(ctx, args.id);
              await ctx.db.field.merge(table, args.id, field, { update: args.update });
              return null;
            },
          }),
        }) as EmbeddedDocFunctions<Replicated, Table, Field>,
      internalQuery: buildQueryBuilder<Replicated, "internal">(
        internalQueryGeneric,
        options.component,
        tableNames,
        mergeFields,
        requiredMergeFields,
        placements,
        options.manifest,
      ),
      internalMutation: buildMutationBuilder<Replicated, "internal">(
        internalMutationGeneric,
        options.component,
        tableNames,
        mergeFields,
        requiredMergeFields,
        storageIdPaths,
        placements,
        options.manifest,
      ),
    },
    remote: {
      query: buildRemoteBuilder<EmbeddedQueryBuilder<Server, "public">>(queryGeneric),
      mutation: buildRemoteBuilder<RemoteMutationBuilder<Server, "public">>(mutationGeneric),
      action: buildRemoteBuilder<RemoteActionBuilder<Server, "public">>(actionGeneric),
      internalQuery:
        buildRemoteBuilder<EmbeddedQueryBuilder<Server, "internal">>(internalQueryGeneric),
      internalMutation:
        buildRemoteBuilder<RemoteMutationBuilder<Server, "internal">>(internalMutationGeneric),
      internalAction:
        buildRemoteBuilder<RemoteActionBuilder<Server, "internal">>(internalActionGeneric),
    },
    pull: buildPull(options.component, options.manifest),
    push: buildPush(options.component, tableNames, mergeFields, placements, options.manifest),
    upload: buildUpload(),
    revisions: (table) => buildRevisions(options.component, table),
  };
}

function buildRevisions(component: EmbeddedComponent, table: string) {
  const mutation =
    buildRemoteBuilder<RemoteMutationBuilder<GenericDataModel, "public">>(mutationGeneric);
  const query = buildRemoteBuilder<EmbeddedQueryBuilder<GenericDataModel, "public">>(queryGeneric);
  const { rev } = component;
  return {
    create: mutation({
      args: { id: v.id(table) },
      returns: revisionValidator,
      handler: async (ctx, args) => {
        const document = await ctx.db.get(args.id);
        if (!document) throw new Error(`${table} row not found.`);
        const { _id, _creationTime, ...value } = document;
        return await ctx.runMutation(rev.create, { table, rowId: args.id, value, deleted: false });
      },
    }),
    get: query({
      args: { id: v.id(table), revId: v.string() },
      returns: v.union(revisionValidator, v.null()),
      handler: async (ctx, args) =>
        await ctx.runQuery(rev.get, { table, rowId: args.id, revId: args.revId }),
    }),
    list: query({
      args: {
        where: v.optional(
          v.object({
            id: v.optional(v.id(table)),
            origin: v.optional(revisionOriginValidator),
            status: v.optional(revisionStatusValidator),
            createdBefore: v.optional(v.number()),
          }),
        ),
        paginationOpts: paginationOptsValidator,
      },
      returns: revisionPageValidator,
      handler: async (ctx, args) => {
        const { id, ...where } = args.where ?? {};
        return await ctx.runQuery(rev.list, {
          where: { table, ...where, ...(id === undefined ? {} : { rowId: id }) },
          paginationOpts: args.paginationOpts,
        });
      },
    }),
    // A remote handler's row is its plain columns; the collaborative fields are restored by the
    // component, and read back through a replicated query once the restore has settled.
    restore: mutation({
      args: { id: v.id(table), revId: v.string() },
      returns: revisionValidator,
      handler: async (ctx, args) => {
        if (!(await ctx.db.get(args.id))) throw new Error(`${table} row not found.`);
        const revision = await ctx.runMutation(rev.restore, {
          table,
          rowId: args.id,
          revId: args.revId,
        });
        if (revision.deleted) throw new Error("A deleted revision is not restorable here.");
        await ctx.db.replace(args.id, revision.value);
        return revision;
      },
    }),
    remove: mutation({
      args: { id: v.id(table), revId: v.string(), numItems: v.number() },
      returns: v.object({ deleted: v.number(), isDone: v.boolean() }),
      handler: async (ctx, args) =>
        await ctx.runMutation(rev.remove, {
          table,
          rowId: args.id,
          revId: args.revId,
          numItems: args.numItems,
        }),
    }),
  };
}

// The public builder types each definition by its validators; the wrapper only stamps it, so
// the one cast here is where the untyped wrapper takes the builder's public signature.
function buildRemoteBuilder<Built>(
  base:
    | QueryBuilder<GenericDataModel, FunctionVisibility>
    | MutationBuilder<GenericDataModel, FunctionVisibility>
    | ActionBuilder<GenericDataModel, FunctionVisibility>,
): Built {
  const build = (definition: {
    args?: PropertyValidators | GenericValidator;
    returns?: PropertyValidators | GenericValidator;
    handler: (ctx: unknown, args: Record<string, unknown>) => unknown;
  }) =>
    Object.assign(base(definition), {
      __embeddedHandler: definition.handler,
      __embeddedPlacement: "remote" as const,
    });
  return build as Built;
}

function buildMutationBuilder<
  DataModel extends GenericDataModel,
  Visibility extends FunctionVisibility,
>(
  base: MutationBuilder<GenericDataModel, Visibility>,
  component: EmbeddedComponent,
  tableNames: string[],
  mergeFields: Map<string, Map<string, MergeKind>>,
  requiredMergeFields: Map<string, Map<string, MergeKind>>,
  storageIdPaths: Map<string, CompiledStorageIdPaths>,
  placements: EmbeddedSchemaPlacements,
  manifest?: FunctionManifest,
): EmbeddedMutationBuilder<DataModel, Visibility> {
  // The public builder types each definition by its validators; the wrapper only reads them.
  const build = (definition: {
    args?: PropertyValidators | GenericValidator;
    returns?: PropertyValidators | GenericValidator;
    merge?: QueryMergeDisclosure;
    handler: (ctx: EmbeddedMutationCtx<GenericDataModel>, args: Record<string, unknown>) => unknown;
  }) => {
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
          tableNames,
          mergeFields,
          requiredMergeFields,
          storageIdPaths,
          placements,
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
          const result = await definition.handler(
            hostedIntentCtx(ctx, capture.db, tableNames, placements, manifest),
            authoredArgs,
          );
          // A direct call has no commit to detach through; the rows it deleted are reported
          // so their fields do not outlive them attached.
          const deleted = await capture.deletedMergeRows();
          if (deleted.length > 0) {
            await ctx.runMutation(component.protocol.detach, { rows: deleted });
          }
          return result;
        }
        assertReplicaId(replay.replicaId);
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
          tableNames,
          mergeFields,
          replay.reads,
          placements,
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
          component,
          replay,
          tableNames,
          placements,
          manifest,
        );
        const appCtx: EmbeddedMutationCtx<GenericDataModel> = {
          ...ctx,
          db,
          runQuery: replicatedMutationQuery(ctx, tableNames, placements, manifest),
          runMutation: revisions.runMutation,
          scheduler: schedules.writer(),
          storage: uploads.writer(),
        };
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
  };
  return build as unknown as EmbeddedMutationBuilder<DataModel, Visibility>;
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
  merge: v.array(mergeEffectValidator),
  revisionCheckpoints: v.array(revisionCheckpointValidator),
});

const afterImagesValidator = v.array(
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
);

/**
 * A client's replay of one local mutation, as the replicated mutation receives it under the
 * reserved argument: everything but the mutation's own name and arguments, which the call
 * itself carries.
 */
const replayRequestValidator = v.object({
  ...replayValidator.fields,
  afterImages: afterImagesValidator,
});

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
    private readonly replay: ReplayRequest | null,
    private readonly tableNames: string[],
    private readonly placements: EmbeddedSchemaPlacements,
    private readonly manifest?: FunctionManifest,
  ) {
    const path = referencePath(component.rev.create);
    if (!path?.endsWith("/rev/create")) {
      throw new Error("Embedded revision component reference is malformed.");
    }
    this.prefix = path.slice(0, -"/rev/create".length);
    this.get = component.rev.get;
    this.createReplay = component.rev.createReplay;
    this.retain = component.rev.retain;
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

  readonly runMutation = mutationCall<GenericDataModel>(async (ref, args) => {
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
      if (componentPath(ref) === undefined) {
        assertReplicatedReference(this.manifest, ref, "mutation");
        throw new Error(
          "Embedded replicated mutations cannot call nested app mutations until their writes can join the parent replay capture.",
        );
      }
      return await this.invoked(ref, args);
    }
    if (operation !== "restore") return await this.invoked(ref, args);

    const displaced = await this.current(args);
    const selected = record(this.projectResult(await this.inspect(this.get, args)));
    if (selected === undefined) throw new Error("Revision not found.");
    const target = revisionExpectation(selected);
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
  });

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
    const current = await row(this.capture.db, table, rowId);
    return current === null
      ? { table, rowId, deleted: true }
      : projectRevisionExpectation(this.placements, this.tableNames, {
          table,
          rowId,
          deleted: false,
          value: withoutSystemFields(current),
        });
  }

  /** The merge snapshots the replay carried for its next revision checkpoint, in order. */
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
      throw new Error("A deleted revision cannot carry merge checkpoints.");
    }
    if (checkpoint.snapshots.length > 1_024) {
      throw new Error("Revision has too many merge fields.");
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

function revisionExpectation(args: Record<string, unknown>): RevisionExpectation {
  return {
    table: String(args.table),
    rowId: String(args.rowId),
    deleted: args.deleted === true,
    ...(args.deleted === true ? {} : { value: record(args.value) }),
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
  for (const part of path.split(".")) current = record(current)?.[part];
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
    ...replayRequestValidator.fields,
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
      currentRuntime(args.runtime);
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

const pullReturnsValidator = v.union(
  v.object({
    identity: v.any(),
    identityKey: v.optional(v.string()),
    contractId: v.literal(CURRENT_WIRE_CONTRACT_ID),
  }),
  v.object({
    members: v.array(v.object({ table: v.string(), rowId: v.string() })),
    changes: v.array(pullChangeValidator),
    merge: v.array(pullMergeValidator),
    result: v.any(),
    resultRows: v.array(resultRowValidator),
  }),
  v.object({
    checkpoint: mergeCheckpointManifestValidator,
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
);

function buildPull(
  component: EmbeddedComponent,
  manifest?: FunctionManifest,
): RegisteredQuery<
  "public",
  { request: Infer<typeof pullRequestValidator> },
  Infer<typeof pullReturnsValidator>
> {
  return queryGeneric({
    args: { request: pullRequestValidator },
    returns: pullReturnsValidator,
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
      const runtime = currentRuntime(args.runtime);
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
        if (!replicatedMergeRow(rows, args)) return { kind: "stale" as const };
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
        if (!replicatedMergeRow(rows, args)) return { kind: "stale" as const };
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
    parent = Array.isArray(parent) ? parent[Number(segment)] : record(parent)?.[segment];
  }
  const pagination = record(parent);
  if (pagination === undefined) {
    throw new Error("Embedded cursor resolution target is not pagination options.");
  }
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
  const value = record(result);
  if (value === undefined) {
    throw new Error("Embedded cursor target must return a pagination result.");
  }
  const { page, continueCursor, isDone } = value;
  const rows = Array.isArray(page)
    ? page.flatMap((row) => {
        const id = record(row)?._id;
        return typeof id === "string" ? [{ _id: id }] : [];
      })
    : [];
  if (
    !Array.isArray(page) ||
    rows.length !== page.length ||
    rows.length > 1 ||
    typeof continueCursor !== "string" ||
    typeof isDone !== "boolean"
  ) {
    throw new Error("Embedded cursor target changed the standard pagination result.");
  }
  return { page: rows, continueCursor, isDone };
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
  mergeFields: Map<string, Map<string, MergeKind>>,
  placements: EmbeddedSchemaPlacements,
  manifest?: FunctionManifest,
) {
  return mutationGeneric({
    args: { request: pushRequestValidator },
    returns: v.union(wireSettlementValidator, v.null()),
    handler: async (ctx, { request: args }): Promise<Settlement | null> => {
      if (args.kind === "progress") {
        assertReplicaId(args.replicaId);
        currentRuntime(args.runtime);
        const identity = await identityAttribute(ctx);
        await ctx.runMutation(component.protocol.progress, {
          replicaId: args.replicaId,
          consumedSeq: args.consumedSeq,
          ...(identity === null ? {} : { identity }),
        });
        return null;
      }
      const runtime = currentRuntime(args.runtime);
      if (args.kind === "mutation") {
        assertReplicaId(args.replicaId);
        const identity = await identityAttribute(ctx);
        const { kind: _kind, functionName, args: authoredArgs, ...replay } = args;
        const { requestId } = await ctx.meta.getRequestMetadata();
        const { fingerprint, logicalFingerprint, tokenHash } = await replayHashes(
          requestId,
          functionName,
          authoredArgs,
          replay,
        );
        const target = makeFunctionReference<"mutation", Record<string, unknown>, unknown>(
          functionName,
        );
        // The replicated mutation replays the request itself and returns the wire settlement;
        // this call only survives its failure, which rolls the replay back and settles here.
        try {
          assertReplicatedTarget(manifest, functionName, "mutation");
          assertWireAfterImages(replay.afterImages, placements);
          if (Object.hasOwn(authoredArgs, REPLAY_FIELD)) {
            throw new Error(`Embedded mutation argument ${REPLAY_FIELD} is reserved.`);
          }
          const settlement = replayedSettlement(
            await ctx.runMutation(target, { ...authoredArgs, [REPLAY_FIELD]: replay }),
          );
          if (settlement === undefined) {
            throw new ConvexError({
              code: "EMBEDDED_INELIGIBLE_FUNCTION",
              message: "Only mutations created by defineEmbedded can be replayed.",
            });
          }
          return settlement;
        } catch (error) {
          const duplicate = duplicateSettlement(error);
          if (duplicate !== null) {
            return withCarriedEffectRows(
              replay.merge,
              await refreshAppliedSettlement(ctx, duplicate, tableNames, mergeFields, placements),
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
              `embedded push ${replay.mutationId} (${functionName}) conflicted: ${failure.reason ?? "no witness detail"}`,
            );
          }
          const changes = await authoritativeChanges(
            ctx,
            targets,
            tableNames,
            mergeFields,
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
                  mergeFields,
                );
          const settlement = failureSettlement(replay.mutationId, failure.code, failure.reason);
          return await ctx.runMutation(component.protocol.commit, {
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
          });
        }
      }
      throw new Error("Unknown Embedded protocol push.");
    },
  });
}

function withCarriedEffectRows(
  carried: Array<{ effectId: string; rowId: string }>,
  settlement: Settlement,
): Settlement {
  if (carried.length === 0 || settlement.merge.length === 0) return settlement;
  const rows = new Map(carried.map((effect) => [effect.effectId, effect.rowId]));
  return {
    ...settlement,
    merge: settlement.merge.map((effect) => ({
      ...effect,
      rowId: rows.get(effect.effectId) ?? effect.rowId,
    })),
  };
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
    if (candidate.content !== "value") continue;
    const value = record(candidate.value);
    if (value === undefined) {
      throw new ConvexError({
        code: "EMBEDDED_AFTER_IMAGE",
        message: `After-image for ${candidate.table} is not a document.`,
      });
    }
    if (
      canonicalJson(projectWireDoc(placements, candidate.table, value)) !== canonicalJson(value)
    ) {
      throw new ConvexError({
        code: "EMBEDDED_AFTER_IMAGE",
        message: `After-image contains non-replicated fields for ${candidate.table}.`,
      });
    }
  }
}

function mutationReturnsValidator(
  returns: PropertyValidators | GenericValidator | undefined,
): GenericValidator | undefined {
  if (returns === undefined) return undefined;
  return v.union(asObjectValidator(returns), wireSettlementValidator);
}

class WriteCapture implements Projection {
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
  private readonly initialMerge = new Map<
    string,
    { table: string; rowId: string; fields: Map<string, unknown> }
  >();
  private readonly materialized = new Map<string, GenericDocument>();
  private readonly restoreGrants = new Map<string, RevisionExpectation>();
  /**
   * Rows read in this transaction, by table and id. One replay reads the same row for its
   * witness, its handler, its merge write, and its change set; each read is a database round
   * trip, so a row is read once and dropped when this capture writes it.
   */
  private readonly rows = new Map<string, GenericDocument | null>();
  private hostedOnly = false;
  readonly db: CapturedWriter;

  constructor(
    private readonly real: HostedWriter,
    private readonly tableNames: string[],
    private readonly mergeFields: Map<string, Map<string, MergeKind>>,
    private readonly requiredMergeFields: Map<string, Map<string, MergeKind>>,
    private readonly storageIdPaths: Map<string, CompiledStorageIdPaths>,
    readonly placements: EmbeddedSchemaPlacements,
    private readonly hydrate: (
      rows: Array<{ table: string; rowId: string; fields: string[] }>,
    ) => Promise<Array<{ table: string; rowId: string; values: GenericDocument }>>,
    private readonly disclosure?: QueryMergeDisclosure,
  ) {
    this.db = new CapturedWriter(this, real);
  }

  inserts(): Array<{ ordinal: number; table: string; id: string }> {
    return this.insertOrder.map((insert, ordinal) => ({ ordinal, ...insert }));
  }

  inserted(table: string, id: string): boolean {
    return this.insertOrder.some((insert) => insert.table === table && insert.id === id);
  }

  withInitialMerge<T extends Record<string, unknown>>(table: string, id: string, row: T): T {
    const initial = this.initialMerge.get(`${table}\u0000${id}`);
    if (!initial) return row;
    const merged: T = { ...row };
    for (const [field, value] of initial.fields) assignFieldPath(merged, field, value);
    return merged;
  }

  rejectHostedMerge(): void {
    this.hostedOnly = true;
  }

  private assertHostedMergeInsert(table: string, value: unknown): void {
    if (!this.hostedOnly) return;
    if (value === null || typeof value !== "object" || Array.isArray(value)) return;
    const declared = this.mergeFields.get(table);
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
      const current = await this.known(touched.table, touched.id);
      if (current === null) {
        if (touched.inserted) continue;
        changes.push({
          op: "del",
          table: touched.table,
          rowId: touched.id,
          contentHash: await hashValue(null),
        });
      } else {
        const wire = projectWireDoc(this.placements, touched.table, current);
        changes.push({
          op: "put",
          table: touched.table,
          rowId: touched.id,
          fields: wire,
          contentHash: await hashDocument(wire, this.mergeFields.get(touched.table)?.keys()),
        });
      }
    }
    return changes;
  }

  mergeOnlyRows(): Set<string> {
    const keys = new Set<string>();
    for (const touched of this.touched.values()) {
      if (!touched.plain) keys.add(`${touched.table}\u0000${touched.id}`);
    }
    return keys;
  }

  initializers(): Array<{ table: string; rowId: string; field: string; value: unknown }> {
    const result: Array<{ table: string; rowId: string; field: string; value: unknown }> = [];
    for (const { table, rowId, fields } of this.initialMerge.values()) {
      for (const [field, value] of fields) result.push({ table, rowId, field, value });
    }
    return result;
  }

  async writeMerge(effect: MergeEffect): Promise<void> {
    await this.track(effect.table, effect.rowId, false);
  }

  async files(): Promise<Array<{ storageId: string; delta: number }>> {
    const deltas = new Map<string, number>();
    for (const touched of this.touched.values()) {
      const paths = this.storageIdPaths.get(touched.table);
      if (!paths) continue;
      const after = await this.known(touched.table, touched.id);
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

  async insert<T extends string>(table: T, value: GenericDocument): Promise<GenericId<T>> {
    assertReplicatedTable(this.tableNames, table);
    this.assertReplicatedWrite(table, value);
    this.assertHostedMergeInsert(table, value);
    const id = await this.real.insert(table, this.plainValue(table, value));
    this.recordInitialMerge(table, id, value);
    this.trackInserted(table, id);
    this.insertOrder.push({ table, id });
    return id;
  }

  async patch(
    table: string,
    id: GenericId<string>,
    value: PatchValue<GenericDocument>,
  ): Promise<void> {
    this.assertPlain(table, value);
    this.assertReplicatedWrite(table, value);
    await this.track(table, id, true);
    await this.real.patch(table, id, this.plainValue(table, value));
    this.rows.delete(`${table}\u0000${id}`);
  }

  async replace(table: string, id: GenericId<string>, value: GenericDocument): Promise<void> {
    const restore = this.revisionRestores("replace", table, id, value);
    if (!restore) {
      this.assertPlain(table, value);
      this.assertReplicatedWrite(table, value);
    }
    await this.track(table, id, true);
    const replaced = restore
      ? value
      : this.withPreservedRemoteMerge(table, value, await this.row(table, id));
    await this.real.replace(table, id, this.plainValue(table, replaced));
    this.rows.delete(`${table}\u0000${id}`);
    if (restore) this.restoreGrants.delete(`${table}\u0000${id}`);
  }

  async delete(table: string, id: GenericId<string>): Promise<void> {
    const restore = this.revisionRestores("delete", table, id, undefined);
    await this.track(table, id, true);
    await this.real.delete(table, id);
    this.rows.delete(`${table}\u0000${id}`);
    if (restore) this.restoreGrants.delete(`${table}\u0000${id}`);
  }

  async read(table: string, id: GenericId<string>): Promise<GenericDocument | null> {
    return this.project(table, await this.row(table, id));
  }

  /** Rows of collaborative tables this mutation deleted, whose fields the component still holds. */
  async deletedMergeRows(): Promise<Array<{ table: string; rowId: string }>> {
    const rows: Array<{ table: string; rowId: string }> = [];
    for (const touched of this.touched.values()) {
      if (touched.inserted || !this.mergeFields.has(touched.table)) continue;
      if ((await this.known(touched.table, touched.id)) === null) {
        rows.push({ table: touched.table, rowId: touched.id });
      }
    }
    return rows;
  }

  /** The row as the deployment holds it, read once per transaction until this capture writes it. */
  async row(table: string, id: GenericId<string>): Promise<GenericDocument | null> {
    const key = `${table}\u0000${id}`;
    const cached = this.rows.get(key);
    if (cached !== undefined) return cached === null ? null : structuredClone(cached);
    const current = await this.real.get(table, id);
    this.rows.set(key, current);
    return current === null ? null : structuredClone(current);
  }

  /** `row` for an id that arrived on the wire and may not name a document. */
  async known(table: string, id: string): Promise<GenericDocument | null> {
    const found = this.real.normalizeId(table, id);
    return found === null ? null : this.row(table, found);
  }

  query(table: string): ProjectedQuery {
    assertReplicatedTable(this.tableNames, table);
    return new ProjectedQuery(this, table, this.real.query(table));
  }

  locate(id: string): { table: string; id: GenericId<string> } {
    const row = locate(this.real, this.tableNames, id);
    if (row === undefined) {
      throw new Error("Unable to resolve the table for an unqualified document ID.");
    }
    return row;
  }

  async projectRows(table: string, rows: GenericDocument[]): Promise<GenericDocument[]> {
    const projected = await Promise.all(rows.map((row) => this.project(table, row)));
    return projected.flatMap((row) => (row === null ? [] : [row]));
  }

  private revisionRestores(
    kind: "replace" | "delete",
    table: string,
    id: string,
    value: unknown,
  ): boolean {
    const grant = this.restoreGrants.get(`${table}\u0000${id}`);
    if (!grant) return false;
    if (kind === "delete") return grant.deleted;
    return !grant.deleted && canonicalJson(value) === canonicalJson(grant.value);
  }

  private assertPlain(table: string, value: PatchValue<GenericDocument>): void {
    const declared = this.mergeFields.get(table);
    if (!declared) return;
    for (const field of Object.keys(value)) {
      if (declared.has(field)) {
        throw new ConvexError({
          code: "EMBEDDED_MERGE_WRITE",
          message: `Use ctx.db.${declared.get(field)} intent methods for ${table}.${field}.`,
        });
      }
    }
  }

  private plainValue<T extends PatchValue<GenericDocument>>(table: string, value: T): T {
    const fields = this.mergeFields.get(table);
    if (!fields || fields.size === 0) return value;
    const plain: T = { ...value };
    for (const field of fields.keys()) assignFieldPath(plain, field, DELETE_FIELD);
    return plain;
  }

  private withPreservedRemoteMerge(
    table: string,
    value: GenericDocument,
    current: GenericDocument | null,
  ): GenericDocument {
    const preserved = Object.fromEntries(
      fieldPlacements(this.placements, table).remote.flatMap((field) =>
        current && Object.hasOwn(current, field) ? [[field, current[field]]] : [],
      ),
    );
    return { ...value, ...preserved };
  }

  private recordInitialMerge(table: string, id: string, value: GenericDocument): void {
    const declared = this.mergeFields.get(table);
    if (!declared) return;
    const initial = new Map<string, unknown>();
    for (const [field, kind] of declared) {
      const initialValue = readField(value, field);
      if (
        initialValue !== undefined &&
        canonicalJson(initialValue) !== canonicalJson(emptyMergeValue(kind))
      ) {
        initial.set(field, initialValue);
      }
    }
    if (initial.size > 0) {
      this.initialMerge.set(`${table}\u0000${id}`, { table, rowId: id, fields: initial });
    }
  }

  private assertReplicatedWrite(table: string, value: PatchValue<GenericDocument>): void {
    const forbidden = new Set([
      ...fieldPlacements(this.placements, table).remote,
      ...fieldPlacements(this.placements, table).local,
    ]);
    const field = Object.keys(value).find((name) => forbidden.has(name));
    if (field !== undefined) {
      throw new Error(`Replicated functions cannot write non-replicated field ${table}.${field}.`);
    }
  }

  async project(table: string, value: GenericDocument | null): Promise<GenericDocument | null> {
    if (value === null) return null;
    const projected = projectWireDoc(this.placements, table, value);
    const fields = this.mergeFields.get(table);
    if (!fields || fields.size === 0) return projected;
    const id = projected._id;
    if (typeof id !== "string") return projected;
    const declared = [...fields.keys()];
    const disclosed = disclosedFields(this.disclosure, table, declared);
    const overlay = disclosed.length === 0 ? {} : await this.overlay(table, id, disclosed);
    return guardDisclosure(
      table,
      this.withInitialMerge(table, id, { ...projected, ...overlay }),
      declared,
      disclosed,
    );
  }

  private async overlay(table: string, id: string, fields: string[]): Promise<GenericDocument> {
    const key = `${table}\u0000${id}`;
    const memo = this.materialized.get(key);
    if (memo !== undefined) return memo;
    const [hydrated] = await this.hydrate([{ table, rowId: id, fields }]);
    const values = withEmptyMergeValues(
      this.requiredMergeFields.get(table),
      hydrated?.values ?? {},
    );
    this.materialized.set(key, values);
    return values;
  }

  private async track(table: string, id: string, plain: boolean): Promise<void> {
    const key = `${table}\u0000${id}`;
    const existing = this.touched.get(key);
    if (existing) {
      if (plain) existing.plain = true;
      return;
    }
    const before = await this.known(table, id);
    this.touched.set(key, { table, id, inserted: false, before, plain });
  }

  private trackInserted(table: string, id: string): void {
    const key = `${table}\u0000${id}`;
    if (this.touched.has(key)) return;
    this.touched.set(key, { table, id, inserted: true, before: null, plain: true });
  }
}

type HostedWriter = GenericDatabaseWriter<GenericDataModel>;

/**
 * Convex types an index range builder by the static shape of one index; a read witness names its
 * index and bounds at runtime, so the same builder is driven through this shape-free view of it.
 */
interface DynamicRange extends IndexRange {
  eq(field: string, value: Value): DynamicRange;
  gt(field: string, value: Value): DynamicRange;
  gte(field: string, value: Value): DynamicRange;
  lt(field: string, value: Value): IndexRange;
  lte(field: string, value: Value): IndexRange;
}

function witnessRange(
  builder: IndexRangeBuilder<GenericDocument, string[]>,
  witness: Extract<ReadWitness, { kind: "range" }>,
  commitTs: Value,
): IndexRange {
  const bound = (edge: { value: Value; commitTs?: true }): Value =>
    edge.commitTs === true ? commitTs : edge.value;
  let range = builder as DynamicRange;
  for (const equality of witness.equality) range = range.eq(equality.field, bound(equality));
  if (witness.lower !== undefined) {
    range = witness.lower.inclusive
      ? range.gte(witness.lower.field, bound(witness.lower))
      : range.gt(witness.lower.field, bound(witness.lower));
  }
  if (witness.upper === undefined) return range;
  return witness.upper.inclusive
    ? range.lte(witness.upper.field, bound(witness.upper))
    : range.lt(witness.upper.field, bound(witness.upper));
}
// Convex does not export its `PatchValue`; this is its definition.
type PatchValue<T> = { [P in keyof T]?: undefined extends T[P] ? T[P] | undefined : T[P] };

class CapturedWriter implements HostedWriter {
  constructor(
    private readonly capture: WriteCapture,
    private readonly real: HostedWriter,
  ) {}

  get system(): HostedWriter["system"] {
    return this.real.system;
  }

  get vars(): HostedWriter["vars"] {
    return this.real.vars;
  }

  normalizeId<T extends string>(table: T, id: string): GenericId<T> | null {
    return this.real.normalizeId(table, id);
  }

  async get(tableOrId: string, maybeId?: GenericId<string>): Promise<GenericDocument | null> {
    const [table, id] = this.address(tableOrId, maybeId);
    return this.capture.read(table, id);
  }

  query(table: string): ProjectedQuery {
    return this.capture.query(table);
  }

  table(table: string): CapturedTable {
    return new CapturedTable(this.capture, this.real, table);
  }

  async insert<T extends string>(table: T, value: GenericDocument): Promise<GenericId<T>> {
    return await this.capture.insert(table, value);
  }

  async patch(
    tableOrId: string,
    idOrValue: GenericId<string> | PatchValue<GenericDocument>,
    maybeValue?: PatchValue<GenericDocument>,
  ): Promise<void> {
    const [table, id, value] = this.write(tableOrId, idOrValue, maybeValue);
    await this.capture.patch(table, id, value);
  }

  async replace(
    tableOrId: string,
    idOrValue: GenericId<string> | GenericDocument,
    maybeValue?: GenericDocument,
  ): Promise<void> {
    const [table, id, value] = this.write(tableOrId, idOrValue, maybeValue);
    await this.capture.replace(table, id, value);
  }

  async delete(tableOrId: string, maybeId?: GenericId<string>): Promise<void> {
    const [table, id] = this.address(tableOrId, maybeId);
    await this.capture.delete(table, id);
  }

  private address(
    tableOrId: string,
    maybeId: GenericId<string> | undefined,
  ): [table: string, id: GenericId<string>] {
    if (maybeId !== undefined) return [tableOrId, maybeId];
    const { table, id } = this.capture.locate(tableOrId);
    return [table, id];
  }

  private write<V extends PatchValue<GenericDocument>>(
    tableOrId: string,
    idOrValue: GenericId<string> | V,
    maybeValue: V | undefined,
  ): [table: string, id: GenericId<string>, value: V] {
    if (typeof idOrValue === "string") {
      if (maybeValue === undefined) throw new Error("A table write needs the document value.");
      return [tableOrId, idOrValue, maybeValue];
    }
    const { table, id } = this.capture.locate(tableOrId);
    return [table, id, idOrValue];
  }
}

class CapturedTable extends ProjectedTable {
  constructor(
    private readonly capture: WriteCapture,
    real: HostedReader,
    table: string,
  ) {
    super(capture, real, table);
  }

  insert(value: GenericDocument): Promise<GenericId<string>> {
    return this.capture.insert(this.table, value);
  }

  patch(id: GenericId<string>, value: PatchValue<GenericDocument>): Promise<void> {
    return this.capture.patch(this.table, id, value);
  }

  replace(id: GenericId<string>, value: GenericDocument): Promise<void> {
    return this.capture.replace(this.table, id, value);
  }

  delete(id: GenericId<string>): Promise<void> {
    return this.capture.delete(this.table, id);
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
    const real = this.real;
    return {
      runAfter: (delay, reference, ...args) => this.noted(real.runAfter(delay, reference, ...args)),
      runAt: (at, reference, ...args) => this.noted(real.runAt(at, reference, ...args)),
      cancel: (id) => real.cancel(id),
    };
  }

  private async noted<Id extends string>(scheduled: Promise<Id>): Promise<Id> {
    const id = await scheduled;
    this.allocated.push(id);
    return id;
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
    const real = this.real;
    return {
      generateUploadUrl: async () => {
        const url = await real.generateUploadUrl();
        this.allocated.push(url);
        return url;
      },
      getUrl: (id: GenericId<"_storage">) => real.getUrl(id),
      getMetadata: (id: GenericId<"_storage">) => real.getMetadata(id),
      delete: (id: GenericId<"_storage">) => real.delete(id),
    };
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
        "A direct hosted call to a mutation that executes a merge intent method fails unless it carries an Embedded-generated effect.",
    });
  };
  const db: GenericDatabaseWriter<DataModel> & MergeIntentWriter = Object.assign(projectedDb, {
    count: { add: reject },
    field: { merge: reject },
    set: { add: reject, delete: reject },
    text: { splice: reject },
  });
  return {
    ...ctx,
    db,
    runQuery: replicatedMutationQuery(ctx, tableNames, placements, manifest),
    runMutation: replicatedMutationCall(ctx, tableNames, placements, manifest),
  };
}

function replicatedMutationQuery<DataModel extends GenericDataModel>(
  ctx: GenericMutationCtx<DataModel>,
  tableNames: string[],
  placements: EmbeddedSchemaPlacements,
  manifest?: FunctionManifest,
): GenericMutationCtx<DataModel>["runQuery"] {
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

function replicatedMutationCall<DataModel extends GenericDataModel>(
  ctx: GenericMutationCtx<DataModel>,
  tableNames: string[],
  placements: EmbeddedSchemaPlacements,
  manifest?: FunctionManifest,
): GenericMutationCtx<DataModel>["runMutation"] {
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
  private readonly initializerEffects: MergeEffect[];
  private readonly intentEffects: MergeEffect[];
  private readonly rowBindings = new Map<string, string>();
  private readonly boundRows = new Set<string>();
  private readonly operated = new Set<string>();

  constructor(
    private readonly capture: WriteCapture,
    private readonly effects: MergeEffect[],
    private readonly mergeFields: Map<string, Map<string, MergeKind>>,
  ) {
    const boundary = effects.findIndex((effect) => effect.intent.op !== "initialize");
    const split = boundary === -1 ? effects.length : boundary;
    this.initializerEffects = effects.slice(0, split);
    this.intentEffects = effects.slice(split);
    if (this.intentEffects.some((effect) => effect.intent.op === "initialize")) {
      throw new ConvexError({
        code: "EMBEDDED_MERGE_EFFECT",
        message: "merge seed initializers must precede every operation effect.",
      });
    }
  }

  all(): MergeEffect[] {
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
      const kind = this.mergeFields.get(effect.table)?.get(effect.field);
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
          code: "EMBEDDED_MERGE_EFFECT",
          message: "merge initializer does not match its logical insert value.",
        });
      }
      row.fields.delete(effect.field);
      if (row.fields.size === 0) rows.splice(rows.indexOf(row), 1);
      this.initialized += 1;
      await this.capture.writeMerge(this.hosted(effect));
    }
    for (const rows of pending.values()) {
      if (rows.length > 0) {
        throw new ConvexError({
          code: "EMBEDDED_MERGE_EFFECT",
          message: "A collaborative insert carried no merge initializer for one of its fields.",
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
        code: "EMBEDDED_MERGE_EFFECT",
        message: "Mutation did not consume every carried merge effect.",
      });
    }
  }

  private hosted(effect: MergeEffect): MergeEffect {
    const rowId = this.rowBindings.get(effect.rowId);
    return rowId === undefined ? effect : { ...effect, rowId };
  }

  private bindRow(effect: MergeEffect, table: string, hostedRowId: string): boolean {
    if (effect.rowId === hostedRowId) return true;
    const bound = this.rowBindings.get(effect.rowId);
    if (bound !== undefined) return bound === hostedRowId;
    if (this.boundRows.has(hostedRowId)) return false;
    if (!this.capture.inserted(table, hostedRowId)) return false;
    if (this.capture.db.normalizeId(table, effect.rowId) !== null) return false;
    this.rowBindings.set(effect.rowId, hostedRowId);
    this.boundRows.add(hostedRowId);
    return true;
  }

  private async consume(
    kind: MergeKind,
    table: string,
    id: string,
    field: string,
    intent: MergeEffect["intent"],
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
        code: "EMBEDDED_MERGE_EFFECT",
        message: "Missing, reordered, or mismatched merge effect.",
      });
    }
    const carried = effect.intent as { seed?: unknown };
    const authorized =
      carried.seed === undefined || seed === undefined ? intent : { ...intent, seed };
    if (canonicalJson(effect.intent) !== canonicalJson(authorized)) {
      throw new ConvexError({
        code: "EMBEDDED_MERGE_EFFECT",
        message: "merge effect intent does not match the application-authorized operation.",
      });
    }
    if (
      effect.effectId.length === 0 ||
      effect.payload.byteLength === 0 ||
      effect.hash !== (await bytesHash(effect.payload))
    ) {
      throw new ConvexError({
        code: "EMBEDDED_MERGE_EFFECT",
        message: "merge effect identity or causal bytes are invalid.",
      });
    }
    this.operated.add(`${table}\u0000${id}\u0000${field}`);
    await this.capture.writeMerge(this.hosted(effect));
  }

  private async current(table: string, id: string): Promise<Record<string, unknown> | null> {
    return row(this.capture.db, table, id);
  }

  writer(): GenericDatabaseWriter<GenericDataModel> & MergeIntentWriter {
    return Object.assign(this.capture.db, {
      count: {
        add: async (table: string, id: string, field: string, delta: number) => {
          assertIntentField(table, field, "count", this.mergeFields.get(table)?.get(field));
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
      field: {
        merge: async (
          table: string,
          id: string,
          field: string,
          change: { update: ArrayBuffer },
        ) => {
          const kind = this.mergeFields.get(table)?.get(field);
          if (kind === undefined)
            throw new Error(`${table}.${field} is not an embedded merge field`);
          if (!(await this.current(table, id))) {
            throw new Error(`field.merge: document not found: ${id}`);
          }
          const effect = this.intentEffects[this.index];
          if (effect === undefined || !bytesEqual(effect.payload, change.update)) {
            throw new ConvexError({
              code: "EMBEDDED_MERGE_EFFECT",
              message: "Update bytes do not match the carried merge effect.",
            });
          }
          // The carried hash is the update's: the bytes matched it here, and the component
          // verifies it against the payload before anything is written.
          await this.consume(kind, table, id, field, { op: "merge", updateHash: effect.hash });
        },
      },
      set: {
        add: async (table: string, id: string, field: string, value: unknown) => {
          assertIntentField(table, field, "set", this.mergeFields.get(table)?.get(field));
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
          assertIntentField(table, field, "set", this.mergeFields.get(table)?.get(field));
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
          assertIntentField(table, field, "text", this.mergeFields.get(table)?.get(field));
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
  ctx: GenericMutationCtx<GenericDataModel>,
  capture: WriteCapture,
  tableNames: string[],
  mergeFields: Map<string, Map<string, MergeKind>>,
  witnesses: ReadWitness[],
  placements: EmbeddedSchemaPlacements,
  disclosure?: QueryMergeDisclosure,
): Promise<{
  conflict: boolean;
  conflicts: Array<{ table: string; rowId: string }>;
  /** What the first conflicting witness saw against what the deployment holds, for the settlement. */
  reason?: string;
  merge: Array<{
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
  const merge: Array<{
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
      ctx.db.normalizeId(witness.table, witness.rowId) === null
    ) {
      throw new ConvexError({
        code: "EMBEDDED_READ_WITNESS",
        message: "Point witness contains an invalid app-row address.",
      });
    }
    const serverCurrent = await capture.known(witness.table, witness.rowId);
    const current =
      serverCurrent === null ? null : projectWireDoc(placements, witness.table, serverCurrent);
    const currentHash = await hashDocument(current, mergeFields.get(witness.table)?.keys());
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
        ...(mergeFields.get(witness.table)?.keys() ?? []),
      ]),
    );
    for (const field of witness.merge) {
      if (mergeFields.get(witness.table)?.has(field.field) !== true) {
        throw new ConvexError({
          code: "EMBEDDED_READ_WITNESS",
          message: "Point witness addresses an undeclared merge field.",
        });
      }
      if (!disclosed.has(field.field)) continue;
      merge.push({
        table: witness.table,
        rowId: witness.rowId,
        ...field,
        genesis: field.epoch === 0 && field.cursor === undefined,
      });
    }
  }
  if (merge.length > MAX_MERGE_WITNESSES) {
    throw new ConvexError({
      code: "EMBEDDED_READ_WITNESS",
      message: `A mutation may carry at most ${MAX_MERGE_WITNESSES} merge read witnesses; this one carries ${merge.length}. Read fewer collaborative fields per mutation, or split it into several mutations.`,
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
      const rows = await ctx.db
        .query(witness.table)
        .withIndex(witness.index, (builder) => witnessRange(builder, witness, ctx.db.vars.commitTs))
        .order(witness.order)
        .take(limit);
      budget -= rows.length;
      if (rows.length > MAX_TRACKED_ROWS) {
        unsupported = true;
      } else {
        const members = await Promise.all(
          rows.map(async (row) => {
            const wire = projectWireDoc(placements, witness.table, row);
            return {
              id: wire._id,
              hash: await hashDocument(wire, mergeFields.get(witness.table)?.keys()),
            };
          }),
        );
        if ((await hashValue(members)) !== witness.membersHash) {
          conflict = true;
          conflicts.push(
            ...members.flatMap(({ id }) =>
              typeof id === "string" ? [{ table: witness.table, rowId: id }] : [],
            ),
          );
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
    merge,
    unsupported,
    verifiedPoints,
  };
}

function readField(value: unknown, path: string): unknown {
  let current = value;
  for (const segment of path.split(".")) current = record(current)?.[segment];
  return current;
}

const DELETE_FIELD = Symbol("delete field");

function assignFieldPath(value: Record<string, unknown>, path: string, written: unknown): void {
  const parts = path.split(".");
  const last = parts.pop();
  if (!last) return;
  let current: Record<string, unknown> = value;
  for (const part of parts) {
    const child = record(current[part]);
    if (written === DELETE_FIELD) {
      if (child === undefined) return;
      current = child;
    } else {
      const next = { ...child };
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

async function identityAttribute(
  ctx: Pick<GenericQueryCtx<GenericDataModel>, "auth">,
): Promise<string | null> {
  const identity = await ctx.auth.getUserIdentity();
  return identity ? await hashValue(identity.tokenIdentifier) : null;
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
  return error instanceof ConvexError ? (record(error.data) ?? null) : null;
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
        const { table, rowId } = record(target) ?? {};
        return typeof table === "string" && typeof rowId === "string" ? [{ table, rowId }] : [];
      })
    : [];
  return { code, targets, ...(typeof data.reason === "string" ? { reason: data.reason } : {}) };
}

/**
 * The settlement `carrier` brought back from the component, whose return validator already
 * checked its shape on the wire.
 */
/** A wire settlement, or `undefined` for anything else; both hosted paths return it bare. */
function replayedSettlement(value: unknown): Settlement | undefined {
  const replayed = record(value);
  return typeof replayed?.mutationId === "string" && typeof replayed.outcome === "string"
    ? (replayed as Settlement)
    : undefined;
}

function carriedSettlement(carrier: Record<string, unknown>): Settlement | undefined {
  return replayedSettlement(carrier.settlement);
}

/**
 * The identities a replay carries into the component: the request's full fingerprint, its
 * logical one, and the token that ties it to this hosted request. A replicated mutation and the
 * push that forwards to it share the request, so both derive the same token.
 */
async function replayHashes(
  requestId: string,
  functionName: string,
  args: Record<string, unknown>,
  replay: ReplayRequest,
): Promise<{ fingerprint: string; logicalFingerprint: string; tokenHash: string }> {
  const [fingerprint, logicalFingerprint, tokenHash] = await Promise.all([
    hashValue({
      functionName,
      args,
      resultHash: replay.resultHash,
      inserts: replay.inserts,
      reads: replay.reads,
      mutationTime: replay.mutationTime,
      randomSeed: replay.randomSeed,
      schedules: replay.schedules,
      uploads: replay.uploads,
      merge: replay.merge,
      revisionCheckpoints: replay.revisionCheckpoints,
      afterImages: replay.afterImages,
    }),
    hashValue({ functionName, args }),
    hashValue({ requestId, functionName }),
  ]);
  return { fingerprint, logicalFingerprint, tokenHash };
}

function uniqueTargets(
  targets: Array<{ table: string; rowId: string }>,
): Array<{ table: string; rowId: string }> {
  const unique = new Map<string, { table: string; rowId: string }>();
  for (const target of targets) unique.set(`${target.table}\u0000${target.rowId}`, target);
  return Array.from(unique.values());
}

async function authoritativeChanges(
  ctx: GenericMutationCtx<GenericDataModel>,
  targets: Array<{ table: string; rowId: string }>,
  tableNames: string[],
  mergeFields: Map<string, Map<string, MergeKind>>,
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
    const known = ctx.db.normalizeId(table, rowId);
    if (known === null) throw new Error(`Invalid Embedded row ID for ${table}.`);
    const row = await ctx.db.get(table, known);
    if (row === null) {
      changes.push({ op: "del", table, rowId, contentHash: await hashValue(null) });
    } else {
      const wire = projectWireDoc(placements, table, row);
      changes.push({
        op: "put",
        table,
        rowId,
        fields: wire,
        contentHash: await hashDocument(wire, mergeFields.get(table)?.keys()),
      });
    }
  }
  return changes;
}

/** The settlement a duplicate commit carried, when `error` is one. */
function duplicateSettlement(error: unknown): Settlement | null {
  const data =
    convexErrorData(error) ?? (error instanceof Error ? convexErrorData(error.cause) : null);
  if (data === null || data.code !== "EMBEDDED_DUPLICATE") return null;
  return carriedSettlement(data) ?? null;
}

async function refreshAppliedSettlement(
  ctx: GenericMutationCtx<GenericDataModel>,
  settlement: Settlement,
  tableNames: string[],
  mergeFields: Map<string, Map<string, MergeKind>>,
  placements: EmbeddedSchemaPlacements,
): Promise<Settlement> {
  if (settlement.outcome !== "applied") {
    return settlement;
  }
  const originalTargets = new Set(
    settlement.authoritative.map(({ table, rowId }) => `${table}\u0000${rowId}`),
  );
  const targets = uniqueTargets(
    [...settlement.authoritative, ...settlement.merge].map(({ table, rowId }) => ({
      table,
      rowId,
    })),
  );
  if (targets.length === 0) return settlement;
  const current = await authoritativeChanges(ctx, targets, tableNames, mergeFields, placements);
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
  mergeFields: Map<string, Map<string, MergeKind>>,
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
      (await hashDocument(candidate.value, mergeFields.get(candidate.table)?.keys())) !==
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
    return "An authoritative merge dependency advanced after the local mutation ran.";
  }
  if (code === "EMBEDDED_DIVERGENCE") {
    return "The authoritative mutation result diverged from the local mutation result.";
  }
  return "The authoritative mutation rejected the optimistic local write.";
}
