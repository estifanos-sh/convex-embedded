/**
 * Shared schema types and schema conversion helpers for embedded Convex.
 *
 * @remarks
 * Embedded schemas explicitly describe which tables are replicated, hosted-only, or
 * device-only.
 *
 * @packageDocumentation
 */
import { root } from "./disclosure";
import { EmbeddedDefinitionError, EmbeddedInvariantError, hostedError } from "../lib/error";
import {
  defineSchema,
  defineTable,
  docValidator,
  type DataModelFromSchemaDefinition,
  type DefineSchemaOptions,
  type DocValidator,
  type GenericSchema,
  type GenericTableIndexes,
  type GenericTableSearchIndexes,
  type GenericTableVectorIndexes,
  type SchemaDefinition,
  type TableDefinition,
} from "convex/server";
import { v } from "convex/values";
import type {
  GenericValidator,
  GenericId,
  ObjectType,
  OptionalProperty,
  ValidatorJSON,
  VId,
  VObject,
} from "convex/values";
import { compare } from "../lib/compare";
import {
  Annotated,
  encodeValidator,
  fieldMeta,
  audienceMeta,
  readersMeta,
  sealedMeta,
  type EmbeddedMergeValidator,
} from "./meta";
import {
  convexValidator,
  tableMark,
  type EmbeddedFields,
  type EmbeddedTablePlacement,
  type EmbeddedTableValidator,
} from "./table";
import type { StoreSchema, TableDef } from "../storage/types";
import type { Rendered } from "../../../../docs/spec/fields/log.yaml";
import type { Deployment } from "../../../../docs/spec/mutations/replay.yaml";
import type { Audience, Unindexed } from "../../../../docs/spec/fields/sealed.yaml";

type SourceTableTypes<Schema> = Schema extends EmbeddedSchema<infer Tables> ? Tables : never;
type IsCollaborative<Value> = Value extends EmbeddedMergeValidator ? true : false;
type TablePlacementType<Table> =
  Table extends TableDefinition<
    infer Document,
    GenericTableIndexes,
    GenericTableSearchIndexes,
    GenericTableVectorIndexes
  >
    ? Document extends EmbeddedTableValidator<infer Placement>
      ? Placement
      : "remote"
    : never;
type ServerFields<Fields extends EmbeddedFields> = {
  [
    Field in keyof Fields as IsCollaborative<Fields[Field]> extends true ? never : Field
  ]: Fields[Field];
};
/** A replicated table's hosted projection: an object's server fields, a union as declared. */
type ProjectTable<Table> =
  Table extends TableDefinition<
    VObject<unknown, infer Fields extends EmbeddedFields, OptionalProperty, string>,
    infer Indexes,
    infer SearchIndexes,
    infer VectorIndexes
  >
    ? TableDefinition<
        VObject<ObjectType<ServerFields<Fields>>, ServerFields<Fields>>,
        Indexes,
        SearchIndexes,
        VectorIndexes
      >
    : Table;
type HostedTables<Tables extends GenericSchema> = {
  [
    Name in keyof Tables as TablePlacementType<Tables[Name]> extends "local" ? never : Name
  ]: TablePlacementType<Tables[Name]> extends "replicated"
    ? ProjectTable<Tables[Name]>
    : Tables[Name];
};
type ReachedTables<Tables extends GenericSchema> = {
  [
    Name in keyof Tables as TablePlacementType<Tables[Name]> extends "local" ? never : Name
  ]: Tables[Name];
};
type ReplicatedTables<Tables extends GenericSchema> = {
  [
    Name in keyof Tables as TablePlacementType<Tables[Name]> extends "replicated" ? Name : never
  ]: Tables[Name];
};
type DeviceTables<Tables extends GenericSchema> = {
  [
    Name in keyof Tables as TablePlacementType<Tables[Name]> extends "local" | "replicated"
      ? Name
      : never
  ]: Tables[Name];
};

/**
 * Hosted Convex data model derived from an embedded schema: hosted-only and replicated tables,
 * local tables dropped, each replicated table holding its plain fields only.
 *
 * @typeParam Schema The embedded schema definition.
 */
export type ServerDataModel<Schema extends EmbeddedSchema> = DataModelFromSchemaDefinition<
  SchemaDefinition<HostedTables<SourceTableTypes<Schema>>, true>
>;
/**
 * The replicated tables, collaborative fields included: what a replicated function's `ctx`
 * reads. A helper shared by replicated and plain Convex functions is typed on it (often a `Pick`
 * of the tables it reads), so either `ctx` passes for it.
 *
 * @typeParam Schema The embedded schema definition.
 */
export type ReplicatedDataModel<Schema extends EmbeddedSchema> = DataModelFromSchemaDefinition<
  SchemaDefinition<ReplicatedTables<SourceTableTypes<Schema>>, true>
>;
/**
 * What a replicated mutation's `ctx` reaches: the replicated tables, collaborative fields included,
 * and the deployment's own, whose runs the deployment decides ({@link Deployment}).
 *
 * @internal
 */
export type ReachedDataModel<Schema extends EmbeddedSchema> = DataModelFromSchemaDefinition<
  SchemaDefinition<ReachedTables<SourceTableTypes<Schema>>, true>
>;
/**
 * Device-local data model containing local and replicated tables.
 *
 * @typeParam Schema The embedded schema definition.
 */
export type DeviceDataModel<Schema extends EmbeddedSchema> = DataModelFromSchemaDefinition<
  SchemaDefinition<DeviceTables<SourceTableTypes<Schema>>, true>
>;

/** Index names grouped by whether the device runtime can evaluate them. */
export interface EmbeddedIndexPlacements {
  replicated: string[];
  remote: string[];
  local: string[];
}

/** Placement and validator metadata derived from an embedded schema. */
export interface EmbeddedSchemaPlacements {
  replicatedTables: string[];
  remoteTables: string[];
  localTables: string[];
  /** The collaborative fields of each table, sorted. */
  merge: Record<string, string[]>;
  /** The sealed fields of each table that declares one, sorted. */
  sealed: Record<string, string[]>;
  /** The field naming each room table's audience row: its `e.audience` field, else its sealed
   * fields' audience field (docs/spec/sync/peers.yaml, Room). */
  audiences: Record<string, string>;
  indexes: Record<string, EmbeddedIndexPlacements>;
}

/**
 * The application's tables as the device store lays them out; `RuntimeSchema` adds the
 * component's and the hash, so defining a schema never reaches the hasher.
 */
export type StoreTables = Pick<StoreSchema, "tables">;

/** Complete placement and storage interpretation of an embedded application schema. */
export interface EmbeddedSchemaAnalysis {
  placements: EmbeddedSchemaPlacements;
  storeSchema: StoreTables;
  tables: string[];
}

export type MergeField = NonNullable<StoreSchema["tables"][number]["mergeFields"]>[number];

/**
 * A Convex schema annotated with table and field placement metadata: what an embedded client
 * opens, and what Convex deploys, since `tables` and `export()` carry the hosted projection with
 * local tables dropped and replicated tables reduced to their server fields.
 *
 * @typeParam Tables The source table definitions passed to {@link defineEmbeddedSchema}.
 * @public
 */
export class EmbeddedSchema<Tables extends GenericSchema = GenericSchema> {
  /** The declared tables, each carrying its placement. */
  readonly source: Tables;
  readonly strictTableNameTypes = true;
  readonly schemaValidation: boolean;

  /**
   * @param unmarked The placement of a table declared with Convex's own `defineTable`: hosted-only
   * in an embedded schema, replicated when a plain Convex schema is read as one.
   */
  constructor(
    tables: Tables,
    options?: DefineSchemaOptions<true>,
    unmarked: "remote" | "replicated" = "remote",
  ) {
    this.source = Object.freeze({ ...tables });
    this.schemaValidation = options?.schemaValidation ?? true;
    for (const [name, table] of Object.entries(this.source))
      for (const [field, validator] of Object.entries(markedFields(table)))
        sealedMeta.decode(validator)?.place(name, field);
    layoutMark.write(this, new Layout(this.source, unmarked));
    schemaMark.write(this, this);
  }

  /** The hosted projection: local tables dropped, replicated tables reduced to their server fields. */
  get tables(): HostedTables<Tables> {
    // The hosted record is built by placement one table at a time; the mapped type over `Tables`
    // is what that loop computes.
    return layout(this).hosted as HostedTables<Tables>;
  }

  /** The schema `defineEmbeddedSchema` produced, from any copy of this module, or `undefined`. */
  static decode(value: unknown): EmbeddedSchema | undefined {
    return schemaMark.decode(value);
  }

  // `doc` and `id` are Convex's own `SchemaDefinition` members; a name outside the schema refuses
  // as Convex's would.
  doc<Name extends string>(
    name: Name & keyof HostedTables<Tables>,
  ): DocValidator<Name, HostedTables<Tables>[Name & keyof HostedTables<Tables>]["validator"]> {
    return docValidator(name, hostedTable(this.tables, name));
  }

  id<Name extends string>(name: Name & keyof HostedTables<Tables>): VId<GenericId<Name>> {
    hostedTable(this.tables, name);
    return v.id(name);
  }

  /** The hosted schema's JSON, as Convex reads it at deploy: the projection {@link tables} names. */
  export(): string {
    const hosted = defineSchema(this.tables, { schemaValidation: this.schemaValidation });
    return exportDefinition<string>(hosted);
  }

  /** The placement and storage products the bundler serializes into the application artifact. */
  get analysis(): EmbeddedSchemaAnalysis {
    return {
      placements: layout(this).placements,
      storeSchema: layout(this).store,
      tables: [
        ...layout(this).placements.replicatedTables,
        ...layout(this).placements.localTables,
      ].sort(),
    };
  }
}

function hostedTable<Schema extends GenericSchema, Name extends keyof Schema & string>(
  tables: Schema,
  name: Name,
): Schema[Name] {
  const table: Schema[Name] | undefined = tables[name];
  if (table === undefined) {
    throw new EmbeddedDefinitionError(
      `Table "${name}" is not in this schema. Tables in this schema: ${Object.keys(tables).join(", ")}`,
    );
  }
  return table;
}

const schemaMark = /* @__PURE__ */ new Annotated<EmbeddedSchema>("convex-embedded:schema");

/**
 * A schema's layout, each part derived the first time anything reads it: the bundler, the
 * deployment and a device's store read its placements and store, the deployment's export alone its
 * hosted projection, while a device's functions read their schema from the pack, so a device
 * evaluating its modules derives none of it.
 */
class Layout {
  #placed: { placements: EmbeddedSchemaPlacements; store: StoreTables } | undefined;
  #hosted: GenericSchema | undefined;

  constructor(
    private readonly tables: GenericSchema,
    private readonly unmarked: "remote" | "replicated",
  ) {}

  get hosted(): GenericSchema {
    this.#hosted ??= host(this.tables, this.unmarked);
    return this.#hosted;
  }

  get placements(): EmbeddedSchemaPlacements {
    return this.placed.placements;
  }

  get store(): StoreTables {
    return this.placed.store;
  }

  private get placed(): { placements: EmbeddedSchemaPlacements; store: StoreTables } {
    this.#placed ??= place(this.tables, this.unmarked);
    return this.#placed;
  }
}

function place(
  tables: GenericSchema,
  unmarked: "remote" | "replicated",
): { placements: EmbeddedSchemaPlacements; store: StoreTables } {
  const placements: EmbeddedSchemaPlacements = {
    indexes: {},
    localTables: [],
    merge: {},
    remoteTables: [],
    replicatedTables: [],
    sealed: {},
    audiences: {},
  };
  const stored: TableDef[] = [];
  ensureAudiences(tables);
  for (const [name, table] of Object.entries(tables)) {
    const placement = tableMark.decode(table) ?? unmarked;
    placements[`${placement}Tables`].push(name);
    const merge = mergeFieldsForValidator(table.validator);
    const exported = exportDefinition<ExportedTableDefinition>(table);
    const indexes: EmbeddedIndexPlacements = { local: [], remote: [], replicated: [] };
    // The device store evaluates database and search indexes; a staged or vector index is the
    // deployment's alone.
    for (const index of exportedIndexes(exported)) {
      const remote = index.kind !== "database" && index.kind !== "search";
      indexes[placement === "replicated" ? (remote ? "remote" : "replicated") : placement].push(
        index.name,
      );
    }
    for (const list of Object.values(indexes)) list.sort();
    placements.merge[name] = merge.map(({ field }) => field).sort();
    const fields = markedFields(table);
    const sealedFields = Object.entries(fields)
      .flatMap(([field, validator]) => {
        const sealing = sealedMeta.decode(validator);
        const audience = fields[sealing?.audience ?? ""];
        return sealing === undefined || audience?.kind !== "id"
          ? []
          : [
              {
                field,
                audience: sealing.audience,
                table: audience.tableName,
                validator: JSON.stringify(encodeValidator(sealing.validator)),
              },
            ];
      })
      .sort((a, b) => compare(a.field, b.field));
    if (sealedFields.length > 0) placements.sealed[name] = sealedFields.map(({ field }) => field);
    const audienced =
      Object.entries(fields).find(
        ([, validator]) => audienceMeta.decode(validator) !== undefined,
      )?.[0] ?? sealedFields[0]?.audience;
    if (audienced !== undefined) placements.audiences[name] = audienced;
    placements.indexes[name] = indexes;
    if (placement === "remote") continue;
    const readers = Object.entries(fields).flatMap(([field, validator]) => {
      const meta = readersMeta.decode(validator);
      const audience = fields[meta?.audience ?? ""];
      return meta === undefined || audience?.kind !== "id"
        ? []
        : [
            {
              field,
              audience: meta.audience,
              table: audience.tableName,
              verified: meta.verified,
              sealer: meta.sealer,
            },
          ];
    });
    const kept = storeTable(name, placement, exported, indexes.remote, merge);
    stored.push({
      ...kept,
      ...(sealedFields.length === 0 ? {} : { sealedFields }),
      ...(readers[0] === undefined ? {} : { readers: readers[0] }),
    });
  }
  for (const list of [
    placements.localTables,
    placements.remoteTables,
    placements.replicatedTables,
  ]) {
    list.sort();
  }
  return { placements, store: { tables: stored } };
}

/**
 * {@link Audience}: each sealed field names, in its own table, an id of a replicated table some
 * membership table's `e.readers` field names as its audience, and each membership table one
 * `e.readers` field over an id of a replicated table; and no index of any kind reads a sealed field
 * ({@link Unindexed}).
 */
function ensureAudiences(tables: GenericSchema): void {
  const replicated = (name: string) => tableMark.decode(tables[name]) === "replicated";
  const idOf = (fields: Record<string, GenericValidator>, field: string): string | undefined => {
    const validator = fields[field];
    return validator?.kind === "id" && validator.isOptional === "required"
      ? validator.tableName
      : undefined;
  };
  const audiences = new Set<string>();
  for (const [name, table] of Object.entries(tables)) {
    const fields = tryObjectFields(table);
    if (fields === undefined) continue;
    const readers = Object.entries(fields).flatMap(([field, validator]) => {
      const meta = readersMeta.decode(validator);
      return meta === undefined ? [] : [{ field, ...meta }];
    });
    const [members, second] = readers;
    if (second !== undefined)
      throw new EmbeddedDefinitionError(`membership table ${name} declares two e.readers fields`);
    if (members === undefined) continue;
    const audience = idOf(fields, members.audience);
    if (audience === undefined || !replicated(audience))
      throw new EmbeddedDefinitionError(
        `e.readers field ${name}.${members.field} names audience field ${members.audience}, which is not a required v.id of a replicated table`,
      );
    audiences.add(audience);
  }
  for (const [name, table] of Object.entries(tables)) {
    const fields = markedFields(table);
    for (const [field, validator] of Object.entries(fields)) {
      const audienced = audienceMeta.decode(validator);
      if (
        audienced !== undefined &&
        (!audiences.has(audienced.table) || idOf(fields, field) !== audienced.table)
      )
        throw new EmbeddedDefinitionError(
          `e.audience field ${name}.${field} names table ${audienced.table}, which no e.readers membership table names its audience`,
        );
      const sealing = sealedMeta.decode(validator);
      if (sealing === undefined) continue;
      const audience = idOf(fields, sealing.audience);
      if (audience === undefined || !audiences.has(audience))
        throw new EmbeddedDefinitionError(
          `sealed field ${name}.${field} names audience field ${sealing.audience}, which is not a required v.id of a table an e.readers membership table names`,
        );
      for (const index of exportedIndexes(exportDefinition<ExportedTableDefinition>(table)))
        if (index.paths.some((path) => root(path) === field))
          throw new EmbeddedDefinitionError(
            `index ${name}.${index.name} cannot contain sealed field ${field}: the deployment holds only its envelope`,
          );
    }
  }
}

function host(tables: GenericSchema, unmarked: "remote" | "replicated"): GenericSchema {
  ensureAudiences(tables);
  const hosted: GenericSchema = {};
  for (const [name, table] of Object.entries(tables)) {
    const marked = tableMark.decode(table);
    if ((marked ?? unmarked) === "local") continue;
    if (marked !== "replicated") {
      hosted[name] = table;
      continue;
    }
    const exported = exportDefinition<ExportedTableDefinition>(table);
    hosted[name] = projectTableForServer(name, table, exported);
  }
  return hosted;
}

const layoutMark = /* @__PURE__ */ new Annotated<Layout>("convex-embedded:schema-layout");

// A module function, not a private member: a private member would make every separately bundled
// declaration of `EmbeddedSchema` refuse another's instances.
function layout(schema: EmbeddedSchema): Layout {
  const held = layoutMark.decode(schema);
  if (held === undefined) throw new EmbeddedInvariantError("an embedded schema has no layout");
  return held;
}

/**
 * Defines a Convex schema with replicated and device-local table placement, as Convex's
 * `defineSchema`: export it as `convex/schema.ts`'s default, and Convex deploys its hosted
 * projection (local tables dropped, replicated tables reduced to their plain fields) while the
 * bundler lays out the device's store from the whole of it. A table declared with Convex's own
 * `defineTable` is hosted-only: replicated functions cannot read it. See `/guide/functions`.
 *
 * @typeParam Tables The application table definitions.
 * @param tables Table definitions created with {@link replicatedTable}, {@link localTable}, or
 * ordinary hosted Convex tables.
 * @param options Convex's `defineSchema` options.
 * @returns The schema consumed by embedded platform clients and component configuration.
 * @throws {@link EmbeddedError} `EMBEDDED_DEFINITION` for an index over a collaborative field or
 * under a reserved name.
 * @example
 * ```ts
 * const schema = defineEmbeddedSchema({
 *   meta: replicatedTable({
 *     documentId: v.id("documents"),
 *     likes: e.count(),
 *     tags: e.set(v.string()),
 *   }).index("by_documentId", ["documentId"]),
 * });
 * ```
 */
export function defineEmbeddedSchema<Tables extends GenericSchema>(
  tables: Tables,
  options?: DefineSchemaOptions<true>,
): EmbeddedSchema<Tables> {
  return new EmbeddedSchema(tables, options);
}

/** @internal */
export function ensureReplicatedTable(tables: readonly string[], table: string): void {
  if (!tables.includes(table)) {
    throw hostedError(
      "EMBEDDED_UNSUPPORTED",
      `Replicated functions cannot access non-replicated table ${table}.`,
    );
  }
}

/** @internal */
export function ensureReplicatedIndex(
  placements: EmbeddedSchemaPlacements,
  table: string,
  index: unknown,
): void {
  if (typeof index === "string" && placements.indexes[table]?.remote.includes(index) === true) {
    throw hostedError(
      "EMBEDDED_UNSUPPORTED",
      `Replicated functions cannot access remote index ${table}.${index}.`,
    );
  }
}

type IndexShape = { indexDescriptor: string; fields: string[] };
type SearchIndexShape = { indexDescriptor: string; searchField: string; filterFields: string[] };
type VectorIndexShape = {
  indexDescriptor: string;
  vectorField: string;
  dimensions: number;
  filterFields: string[];
};

interface ExportedTableDefinition {
  indexes: IndexShape[];
  stagedDbIndexes: IndexShape[];
  searchIndexes: SearchIndexShape[];
  stagedSearchIndexes: SearchIndexShape[];
  vectorIndexes: VectorIndexShape[];
  stagedVectorIndexes: VectorIndexShape[];
  documentType: ValidatorJSON;
}

/**
 * Every index a table exports: the fields it reads, whether the device store can hold its kind,
 * and the call that declares it again on a hosted projection of the table.
 */
function exportedIndexes(exported: ExportedTableDefinition): Array<{
  name: string;
  paths: string[];
  kind: "database" | "staged database" | "search" | "staged search" | "vector" | "staged vector";
  declare: (table: TableDefinition) => TableDefinition;
}> {
  // A stored index always names at least one field; Convex types that as a non-empty tuple.
  const named = (index: IndexShape): [string, ...string[]] => {
    const [first, ...rest] = index.fields;
    if (first === undefined)
      throw new EmbeddedDefinitionError(`Index ${index.indexDescriptor} has no fields.`);
    return [first, ...rest];
  };
  return [
    ...exported.indexes.map((index) => ({
      name: index.indexDescriptor,
      paths: index.fields,
      kind: "database" as const,
      declare: (table: TableDefinition) => table.index(index.indexDescriptor, named(index)),
    })),
    ...exported.stagedDbIndexes.map((index) => ({
      name: index.indexDescriptor,
      paths: index.fields,
      kind: "staged database" as const,
      declare: (table: TableDefinition) =>
        table.index(index.indexDescriptor, { fields: named(index), staged: true }),
    })),
    ...[
      ...exported.searchIndexes.map((index) => [false, index] as const),
      ...exported.stagedSearchIndexes.map((index) => [true, index] as const),
    ].map(([staged, { indexDescriptor, searchField, filterFields }]) => ({
      name: indexDescriptor,
      paths: [searchField, ...filterFields],
      kind: staged ? ("staged search" as const) : ("search" as const),
      declare: (table: TableDefinition) =>
        staged
          ? table.searchIndex(indexDescriptor, { filterFields, searchField, staged })
          : table.searchIndex(indexDescriptor, { filterFields, searchField }),
    })),
    ...[
      ...exported.vectorIndexes.map((index) => [false, index] as const),
      ...exported.stagedVectorIndexes.map((index) => [true, index] as const),
    ].map(([staged, { indexDescriptor, vectorField, filterFields, dimensions }]) => ({
      name: indexDescriptor,
      paths: [vectorField, ...filterFields],
      kind: staged ? ("staged vector" as const) : ("vector" as const),
      declare: (table: TableDefinition) =>
        staged
          ? table.vectorIndex(indexDescriptor, { dimensions, filterFields, vectorField, staged })
          : table.vectorIndex(indexDescriptor, { dimensions, filterFields, vectorField }),
    })),
  ];
}

/**
 * The hosted projection of a replicated table: its server fields, every index declared again, and
 * the validator `.staged()` attached reduced the same way, which Convex then validates in the
 * background while the projection of the table's own validator stays enforced.
 */
function projectTableForServer(
  name: string,
  table: TableDefinition,
  exported: ExportedTableDefinition,
): TableDefinition {
  const fields = tryObjectFields(table) ?? {};
  let result: TableDefinition = defineTable(hostedValidator(table.validator));
  for (const index of exportedIndexes(exported)) {
    const kind = fieldMeta.decode(fields[root(index.paths[0] ?? "")])?.merge.kind;
    const searched = index.kind === "search" && kind === "text";
    for (const field of index.paths) {
      if (searched && field === index.paths[0]) continue;
      if (fieldMeta.decode(fields[root(field)]) !== undefined) {
        throw new EmbeddedDefinitionError(
          `index ${name}.${index.name} cannot contain collaborative field ${field}; index an explicit derived field instead`,
        );
      }
    }
    result = index.declare(result);
  }
  const staged = stagedValidator(table);
  if (staged === undefined) return result;
  if (staged.kind !== "object" && mergeFieldsForValidator(table.validator).length > 0)
    throw new EmbeddedDefinitionError(`${name} must stage an object field map`);
  return result.staged(hostedValidator(staged));
}

/** A replicated table's validator as its hosted row holds it; a union declares no collaborative field. */
function hostedValidator(validator: GenericValidator): GenericValidator {
  return validator.kind === "object" ? v.object(serverFields(validator.fields)) : validator;
}

/**
 * A replicated table's fields as its hosted row holds them: a collaborative one its rendered value,
 * absent until its first write, and which the run's write has already checked ({@link Rendered}).
 */
function serverFields(fields: Record<string, GenericValidator>): Record<string, GenericValidator> {
  return Object.fromEntries(
    Object.entries(fields).map(([fieldName, field]) => {
      const merge = fieldMeta.decode(field)?.merge;
      if (merge === undefined) return [fieldName, field];
      return [fieldName, v.optional(merge.kind === "text" ? v.string() : v.any())];
    }),
  );
}

/**
 * The validator `.staged()` attached to a table, which Convex keeps off its declared surface: a
 * device enforces the table's own validator, as the deployment does until the staged one is moved
 * into `defineTable`.
 */
function stagedValidator(table: TableDefinition): GenericValidator | undefined {
  const staged: unknown = Reflect.get(table, "stagedValidator");
  return convexValidator(staged) ? staged : undefined;
}

/** {@link Audience} */
function markedFields(table: TableDefinition): Record<string, GenericValidator> {
  const members = (validator: GenericValidator): Array<Record<string, GenericValidator>> =>
    validator.kind === "object"
      ? [validator.fields]
      : validator.kind === "union"
        ? validator.members.flatMap(members)
        : [];
  const declared = members(table.validator);
  const merged: Record<string, GenericValidator> = {};
  for (const fields of declared)
    for (const [field, validator] of Object.entries(fields)) {
      const held = merged[field];
      if (held === undefined) merged[field] = validator;
      else if (mark(held) !== mark(validator))
        throw new EmbeddedDefinitionError(
          `union field ${field} is marked e.audience or e.sealed in one member and not alike in another`,
        );
    }
  const audiences = Object.entries(merged).flatMap(([field, validator]) =>
    audienceMeta.decode(validator) !== undefined
      ? [field]
      : (sealedMeta.decode(validator)?.audience ?? []),
  );
  for (const audience of audiences) {
    const named = merged[audience];
    for (const fields of declared) {
      const validator = fields[audience];
      if (
        named?.kind !== "id" ||
        validator?.kind !== "id" ||
        validator.isOptional !== "required" ||
        validator.tableName !== named.tableName
      )
        throw new EmbeddedDefinitionError(
          `union audience field ${audience} must be the same required v.id in every member`,
        );
    }
  }
  return merged;
}

function mark(validator: GenericValidator): string | undefined {
  const audienced = audienceMeta.decode(validator);
  if (audienced !== undefined) return `audience ${audienced.table}`;
  const sealing = sealedMeta.decode(validator);
  if (sealing === undefined) return undefined;
  return `sealed ${sealing.audience} ${JSON.stringify(encodeValidator(sealing.validator))}`;
}

function tryObjectFields(table: TableDefinition): Record<string, GenericValidator> | undefined {
  const { validator } = table;
  return validator.kind === "object" ? validator.fields : undefined;
}

/** Convex keeps `export()` off its declared surface; the definition's own method prints it. */
function exportDefinition<Shape>(definition: object): Shape {
  const method: unknown = Reflect.get(definition, "export");
  if (typeof method !== "function") throw new EmbeddedDefinitionError("definition has no export()");
  return method.call(definition);
}

/** The device store's layout of one table: its indexed columns and the indexes over them. */
function storeTable(
  name: string,
  placement: EmbeddedTablePlacement,
  exported: ExportedTableDefinition,
  remoteIndexes: readonly string[],
  mergeFields: MergeField[],
): TableDef {
  const document = exported.documentType;
  const unsupported = exportedIndexes(exported).find(
    (index) =>
      index.kind !== "database" && index.kind !== "search" && !remoteIndexes.includes(index.name),
  );
  if (unsupported) {
    throw new EmbeddedDefinitionError(
      `embedded storage does not support ${unsupported.kind} indexes on ${name}`,
    );
  }
  const merge = new Set(mergeFields.map((field) => field.field));
  const indexes = [
    ...exported.indexes
      .filter((index) => !remoteIndexes.includes(index.indexDescriptor))
      .map((index) => {
        if (index.indexDescriptor === "by_id" || index.indexDescriptor === "by_creation_time") {
          throw new EmbeddedDefinitionError(
            `index name ${name}.${index.indexDescriptor} is reserved`,
          );
        }
        const collaborative = index.fields.find((field) => merge.has(root(field)));
        if (collaborative !== undefined) {
          throw new EmbeddedDefinitionError(
            `index ${name}.${index.indexDescriptor} cannot contain collaborative field ${collaborative}; index an explicit derived field instead`,
          );
        }
        return {
          name: index.indexDescriptor,
          fields: index.fields.includes("_creationTime")
            ? index.fields
            : [...index.fields, "_creationTime"],
        };
      }),
    { name: "by_id", fields: ["_id"] },
    { name: "by_creation_time", fields: ["_creationTime"] },
  ];
  const searchIndexes = exported.searchIndexes
    .filter((index) => !remoteIndexes.includes(index.indexDescriptor))
    .map(({ indexDescriptor, searchField, filterFields }) => {
      // A collaborative text is searched by its rendered text; no other collaborative field is.
      const text = mergeFields.some((held) => held.field === searchField && held.kind === "text");
      for (const field of [searchField, ...filterFields]) {
        if (merge.has(root(field)) && !(text && field === searchField)) {
          throw new EmbeddedDefinitionError(
            `index ${name}.${indexDescriptor} cannot contain collaborative field ${field}; only a collaborative text can be a search field`,
          );
        }
        if (!declaresPath(document, field.split("."))) {
          throw new EmbeddedDefinitionError(
            `index field ${name}.${field} is not present in the table schema`,
          );
        }
      }
      return { name: indexDescriptor, fields: [searchField, ...filterFields] };
    });
  const columns = new Map<string, string>();
  const column = (field: string): string => {
    if (field === "_id") return "id";
    if (field === "_creationTime") return "creation_time_ms";
    const known = columns.get(field);
    if (known !== undefined) return known;
    if (!declaresPath(document, field.split("."))) {
      throw new EmbeddedDefinitionError(
        `index field ${name}.${field} is not present in the table schema`,
      );
    }
    const preferred = `idx_${sanitize(field)}`;
    const taken = new Set(columns.values());
    let named = preferred.slice(0, 64);
    for (let suffix = 1; taken.has(named); suffix += 1) {
      const tail = `_${suffix}`;
      named = `${preferred.slice(0, 64 - tail.length)}${tail}`;
    }
    columns.set(field, named);
    return named;
  };
  const stored: TableDef = {
    name,
    columns: [],
    ...(mergeFields.length === 0 ? {} : { mergeFields }),
    document,
    indexes: indexes.map((index) => ({
      name: index.name,
      fields: index.fields,
      columns: index.fields.map(column),
    })),
    ...(searchIndexes.length === 0 ? {} : { searchIndexes }),
    placement: placement === "local" ? "device" : "replicated",
  };
  stored.columns = [...columns].map(([field, named]) => ({ name: named, field }));
  ensurePhysicalIdentifiers(stored);
  return stored;
}

export function ensurePhysicalIdentifiers(table: TableDef): void {
  for (const identifier of [
    `doc__${table.name}`,
    ...[...table.indexes, ...(table.searchIndexes ?? [])].map(
      (index) => `ix__${table.name}__${index.name}`,
    ),
  ]) {
    if (!/^[A-Za-z_][A-Za-z0-9_]{0,63}$/.test(identifier)) {
      throw new EmbeddedDefinitionError(
        `embedded storage physical identifier must be valid and at most 64 bytes: ${identifier}`,
      );
    }
  }
}

/**
 * Index columns store order-preserving keys, so any value type is indexable (including a union
 * like `v.union(v.int64(), v.boolean())`); only the field's presence in the document is checked.
 */
function declaresPath(validator: ValidatorJSON, segments: readonly string[]): boolean {
  const [segment, ...rest] = segments;
  if (segment === undefined) return true;
  if (validator.type === "union") {
    return validator.value.some((member) => declaresPath(member, segments));
  }
  const field = validator.type === "object" ? validator.value[segment] : undefined;
  return field !== undefined && declaresPath(field.fieldType, rest);
}

function mergeFieldsForValidator(validator: GenericValidator): MergeField[] {
  if (validator.kind !== "object") return [];
  return Object.entries(validator.fields).flatMap(([field, child]) => {
    const meta = fieldMeta.decode(child);
    if (meta === undefined) return [];
    if (field.includes(".")) {
      throw new EmbeddedDefinitionError(`collaborative field ${field} cannot contain a dot`);
    }
    if (meta.merge.kind === "object") ensureEmptyObject(field, meta.merge.validator);
    const optional = child.isOptional === "optional";
    return [{ field, ...meta.merge, ...(optional ? { optional: true as const } : {}) }];
  });
}

/**
 * A collaborative object holds no keys until the application writes one, so `{}` is the value every
 * `e.object` field materializes before its first edit. Fields that reject `{}` therefore declare a
 * field no reader can ever return; refuse it here rather than at the first read.
 */
function ensureEmptyObject(field: string, validator: ValidatorJSON): void {
  const missing = requiredPath(validator, field);
  if (missing !== undefined) {
    throw new EmbeddedDefinitionError(
      `Collaborative object field ${field} declares fields an empty object does not satisfy: ${missing} is required but absent`,
    );
  }
}

/**
 * The first path in a validator an empty object cannot supply, or `undefined` when it admits `{}`.
 *
 * @remarks
 * This answers the same question `validateJson` would, but the schema zone may not reach the
 * runtime one, so the two change together.
 */
function requiredPath(validator: ValidatorJSON, path: string): string | undefined {
  if (validator.type !== "object") return undefined;
  for (const [name, child] of Object.entries(validator.value)) {
    if (child.optional) continue;
    const nested = `${path}.${name}`;
    return child.fieldType.type === "object"
      ? (requiredPath(child.fieldType, nested) ?? nested)
      : nested;
  }
  return undefined;
}

function sanitize(field: string): string {
  return (
    field
      .replaceAll(/([A-Z]+)([A-Z][a-z])/g, "$1_$2")
      .replaceAll(/([a-z0-9])([A-Z])/g, "$1_$2")
      .toLowerCase()
      .replaceAll(/[^a-z0-9_]/g, "_")
      .replaceAll(/^_+|_+$/g, "") || "field"
  );
}
