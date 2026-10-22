/**
 * Shared schema types and schema conversion helpers for embedded Convex.
 *
 * @remarks
 * Embedded schemas explicitly describe which tables are replicated, hosted-only, or
 * device-only.
 *
 * @packageDocumentation
 */
import { nestedShape } from "./shape";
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
  Validator,
  ValidatorJSON,
  VId,
  VObject,
} from "convex/values";
import { Annotated, fieldMeta, validatorJson, type EmbeddedMergeValidator } from "./meta";
import type { StoreSchema, TableDef } from "../storage/types";

/** Placement assigned to a table materialized by an embedded client. */
export type EmbeddedTablePlacement = "replicated" | "local";

/** Phantom marker used to preserve a table's embedded placement through type inference. */
export interface EmbeddedTableValidator<Placement extends EmbeddedTablePlacement> {
  readonly __embeddedTablePlacement: Placement;
}

type EmbeddedFields = Record<string, GenericValidator>;
/** A document validator, as Convex's `defineTable` takes one: an object, or a union of objects. */
type EmbeddedDocument = Validator<Record<string, unknown>, "required", string>;
type PlacedTable<
  Fields extends EmbeddedFields,
  Placement extends EmbeddedTablePlacement,
> = TableDefinition<VObject<ObjectType<Fields>, Fields> & EmbeddedTableValidator<Placement>>;

/**
 * Declares a table replicated between the device and hosted Convex, as Convex's `defineTable`
 * declares one: a device holds the rows a query it holds lists, `replicated.*` functions read and
 * write it on either side, and plain Convex functions read it on the deployment, where its rows
 * hold its plain fields only. Indexes and search indexes work on the device too; a staged or
 * vector index is the deployment's alone. See `/guide/functions`.
 *
 * @typeParam DocumentSchema The table's document validator: an object, or a union of objects, as
 * Convex's `defineTable` takes. A union table declares no collaborative field.
 * @param documentSchema The table's document validator.
 * @returns A replicated table definition accepted by {@link defineEmbeddedSchema}.
 * @throws {@link EmbeddedError} `EMBEDDED_DEFINITION` for a collaborative field (`e.*`) inside a
 * union member or below the top level of the row.
 */
export function replicatedTable<DocumentSchema extends EmbeddedDocument>(
  documentSchema: DocumentSchema,
): TableDefinition<DocumentSchema & EmbeddedTableValidator<"replicated">>;
/**
 * Declares a table replicated between the device and hosted Convex, as Convex's `defineTable`
 * declares one. A field declared with an `e.*` builder is collaborative: concurrent writes merge.
 * See `/guide/functions` and `/features/collaborative-fields`.
 *
 * @typeParam DocumentSchema The table's Convex field validator map.
 * @param documentSchema The table's Convex field validators.
 * @returns A replicated table definition accepted by {@link defineEmbeddedSchema}.
 * @throws {@link EmbeddedError} `EMBEDDED_DEFINITION` for an `e.*` field below the top level of
 * the row, or a document-only kind outside `e.doc`.
 */
export function replicatedTable<DocumentSchema extends EmbeddedFields>(
  documentSchema: DocumentSchema,
): PlacedTable<DocumentSchema, "replicated">;
export function replicatedTable(
  documentSchema: EmbeddedDocument | EmbeddedFields,
): TableDefinition<GenericValidator & EmbeddedTableValidator<"replicated">> {
  return EmbeddedSchema.mark(defineTable(documentValidator(documentSchema)), "replicated");
}

/**
 * Declares a table stored only on the device: `local.*` functions read and write it, it never
 * reaches the deployment, and `reset()` deletes it.
 *
 * @typeParam DocumentSchema The table's document validator: an object, or a union of objects, as
 * Convex's `defineTable` takes.
 * @param documentSchema The table's document validator.
 * @returns A device-local table definition accepted by {@link defineEmbeddedSchema}.
 */
export function localTable<DocumentSchema extends EmbeddedDocument>(
  documentSchema: DocumentSchema,
): TableDefinition<DocumentSchema & EmbeddedTableValidator<"local">>;
/**
 * Declares a table stored only on the device: `local.*` functions read and write it, it never
 * reaches the deployment, and `reset()` deletes it.
 *
 * @typeParam DocumentSchema The table's Convex field validator map.
 * @param documentSchema The table's Convex field validators.
 * @returns A device-local table definition accepted by {@link defineEmbeddedSchema}.
 * @throws {@link EmbeddedError} `EMBEDDED_DEFINITION` for an `e.*` field: a local table holds
 * plain fields only.
 */
export function localTable<DocumentSchema extends EmbeddedFields>(
  documentSchema: DocumentSchema,
): PlacedTable<DocumentSchema, "local">;
export function localTable(
  documentSchema: EmbeddedDocument | EmbeddedFields,
): TableDefinition<GenericValidator & EmbeddedTableValidator<"local">> {
  return EmbeddedSchema.mark(defineTable(documentValidator(documentSchema)), "local");
}

/** A field map's object validator, as Convex's `defineTable` builds one; a validator as given. */
function documentValidator(document: EmbeddedDocument | EmbeddedFields): GenericValidator {
  return convexValidator(document) ? document : v.object(document);
}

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
  indexes: Record<string, EmbeddedIndexPlacements>;
  validators: Record<string, Record<string, ValidatorJSON>>;
}

/**
 * The application's tables as the device store lays them out; `RuntimeSchema.join` adds the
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

  // The placement rides on the table as a hidden property and on its validator type as a phantom
  // marker; the stamp is where the runtime mark becomes the type-level one.
  static mark<V extends GenericValidator, Placement extends EmbeddedTablePlacement>(
    table: TableDefinition<V>,
    placement: Placement,
  ): TableDefinition<V & EmbeddedTableValidator<Placement>> {
    const helper = placement === "local" ? "localTable" : "replicatedTable";
    const union = table.validator.kind === "union";
    for (const [field, validator] of documentFields(table.validator, helper)) {
      const meta = fieldMeta.decode(validator);
      // A collaborative field's state is keyed by its path in every row of its table; a union
      // member's field is absent from the rows of every other member.
      if (union && (meta !== undefined || nestedShape.decode(validator) !== undefined)) {
        throw new EmbeddedDefinitionError(
          `${helper} field ${field} is declared inside a union: a union table holds plain fields only`,
        );
      }
      if (placement === "local" && meta !== undefined) {
        throw new EmbeddedDefinitionError(`localTable field ${field} cannot use an e.* annotation`);
      }
      if (nestedShape.decode(validator) !== undefined) {
        throw new EmbeddedDefinitionError(
          `${field} declares a kind that lives inside a document: declare it inside e.doc`,
        );
      }
      if (hasNestedEmbeddedAnnotation(validator)) {
        throw new EmbeddedDefinitionError(`embedded field annotation must be top-level: ${field}`);
      }
    }
    return tableMark.write(table, placement);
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

const schemaMark = new Annotated<EmbeddedSchema>("convex-embedded:schema");

/** What a schema derives from its declared tables, kept off its declared shape. */
interface SchemaLayout {
  hosted: GenericSchema;
  placements: EmbeddedSchemaPlacements;
  store: StoreTables;
}

/**
 * A schema's layout, derived the first time anything reads it: the bundler, the deployment and a
 * device's store read it, while a device's functions read their schema from the pack, so a device
 * evaluating its modules never derives it.
 */
class Layout {
  #derived: SchemaLayout | undefined;

  constructor(
    private readonly tables: GenericSchema,
    private readonly unmarked: "remote" | "replicated",
  ) {}

  get hosted(): GenericSchema {
    return this.derived.hosted;
  }

  get placements(): EmbeddedSchemaPlacements {
    return this.derived.placements;
  }

  get store(): StoreTables {
    return this.derived.store;
  }

  private get derived(): SchemaLayout {
    this.#derived ??= derive(this.tables, this.unmarked);
    return this.#derived;
  }
}

function derive(tables: GenericSchema, unmarked: "remote" | "replicated"): SchemaLayout {
  const placements: EmbeddedSchemaPlacements = {
    indexes: {},
    localTables: [],
    merge: {},
    remoteTables: [],
    replicatedTables: [],
    validators: {},
  };
  const hosted: GenericSchema = {};
  const stored: TableDef[] = [];
  for (const [name, table] of Object.entries(tables)) {
    const marked = tableMark.decode(table);
    const placement = marked ?? unmarked;
    placements[`${placement}Tables`].push(name);
    const merge = mergeFieldsForValidator(table.validator);
    const validators: Record<string, ValidatorJSON> = {};
    for (const [field, validator] of Object.entries(
      placement === "remote" ? {} : (tryObjectFields(table) ?? {}),
    )) {
      validators[field] = validatorJson(validator);
    }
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
    placements.validators[name] = validators;
    placements.indexes[name] = indexes;
    if (placement !== "local") {
      hosted[name] = marked === "replicated" ? projectTableForServer(name, table, exported) : table;
    }
    if (placement === "remote") continue;
    stored.push(storeTable(name, placement, exported, indexes.remote, merge));
  }
  for (const list of [
    placements.localTables,
    placements.remoteTables,
    placements.replicatedTables,
  ]) {
    list.sort();
  }
  return { hosted, placements, store: { tables: stored } };
}

const layoutMark = new Annotated<Layout>("convex-embedded:schema-layout");

// A module function, not a private member: a private member would make every separately bundled
// declaration of `EmbeddedSchema` refuse another's instances.
function layout(schema: EmbeddedSchema): SchemaLayout {
  const held = layoutMark.decode(schema);
  if (held === undefined) throw new EmbeddedInvariantError("an embedded schema has no layout");
  return held;
}
const tableMark = new Annotated<EmbeddedTablePlacement>("convex-embedded:table");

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
export function assertReplicatedTable(tables: readonly string[], table: string): void {
  if (!tables.includes(table)) {
    throw hostedError(
      "EMBEDDED_UNSUPPORTED",
      `Replicated functions cannot access non-replicated table ${table}.`,
    );
  }
}

/** @internal */
export function assertReplicatedIndex(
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
  const searched = new Set(exported.searchIndexes.map(({ searchField }) => searchField));
  const fields = tryObjectFields(table) ?? {};
  let result: TableDefinition = defineTable(hostedValidator(table.validator, searched));
  for (const index of exportedIndexes(exported)) {
    for (const field of index.paths) {
      const meta = fieldMeta.decode(fields[root(field)]);
      // The row keeps a collaborative text's rendered text as a plain copy for a search index.
      const mirrored =
        index.kind === "search" && field === index.paths[0] && meta?.merge.kind === "text";
      if (meta !== undefined && !mirrored) {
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
  return result.staged(hostedValidator(staged, searched));
}

/** A replicated table's validator as its hosted row holds it; a union declares no collaborative field. */
function hostedValidator(
  validator: GenericValidator,
  searched: ReadonlySet<string>,
): GenericValidator {
  return validator.kind === "object"
    ? v.object(serverFields(validator.fields, searched))
    : validator;
}

/** A replicated table's fields as its hosted row holds them. */
function serverFields(
  fields: Record<string, GenericValidator>,
  searched: ReadonlySet<string>,
): Record<string, GenericValidator> {
  return Object.fromEntries(
    Object.entries(fields).flatMap(([fieldName, field]) => {
      const meta = fieldMeta.decode(field);
      if (meta === undefined) return [[fieldName, field]];
      // The component holds a collaborative field; the row keeps only a searched text's rendered
      // text, the string Convex's own index covers, and nothing for any other.
      if (meta.merge.kind === "text" && searched.has(fieldName))
        return [[fieldName, v.optional(v.string())]];
      return [[fieldName, v.optional(v.any())]];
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

/** Convex's own test of a validator (convex-js `values/validator.ts` `isValidator`). */
function convexValidator(value: unknown): value is GenericValidator {
  return (
    typeof value === "object" && value !== null && Reflect.get(value, "isConvexValidator") === true
  );
}

/** Every field a document validator declares, each union member's in turn. */
function documentFields(
  validator: GenericValidator,
  helper: string,
): Array<[string, GenericValidator]> {
  if (validator.kind === "object") return Object.entries(validator.fields);
  if (validator.kind === "union")
    return validator.members.flatMap((member) => documentFields(member, helper));
  throw new EmbeddedDefinitionError(`${helper} must declare an object or a union of objects`);
}

function tryObjectFields(table: TableDefinition): Record<string, GenericValidator> | undefined {
  const { validator } = table;
  return validator.kind === "object" ? validator.fields : undefined;
}

// A document declares its nested kinds with the same helpers, so a text, count or set inside an
// `e.doc` is a nested kind rather than a misplaced field annotation.
function hasNestedEmbeddedAnnotation(validator: GenericValidator): boolean {
  const seen = new WeakSet<object>();
  const document = fieldMeta.decode(validator) !== undefined;
  const visit = (value: unknown, root: boolean): boolean => {
    if (typeof value !== "object" || value === null || seen.has(value)) return false;
    seen.add(value);
    const meta = fieldMeta.decode(value);
    const nested =
      document &&
      meta !== undefined &&
      (meta.merge.kind === "text" || meta.merge.kind === "count" || meta.merge.kind === "set");
    if (!root && meta !== undefined && !nested) return true;
    for (const child of Object.values(value)) {
      if (typeof child === "function") continue;
      if (visit(child, false)) return true;
    }
    return false;
  };
  return visit(validator, true);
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
  assertPhysicalIdentifiers(stored);
  return stored;
}

export function assertPhysicalIdentifiers(table: TableDef): void {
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
    if (meta.merge.kind === "doc") assertEmptyDocument(field, meta.merge.projection);
    const optional = child.isOptional === "optional";
    return [{ field, ...meta.merge, ...(optional ? { optional: true as const } : {}) }];
  });
}

/**
 * A structural document holds no containers until the application authors one, so `{}` is the value
 * every `e.doc` field materializes before its first edit. A projection that rejects `{}` therefore
 * declares a field no reader can ever return; refuse it here rather than at the first read.
 */
function assertEmptyDocument(field: string, projection: ValidatorJSON): void {
  const missing = requiredPath(projection, field);
  if (missing !== undefined) {
    throw new EmbeddedDefinitionError(
      `Collaborative document field ${field} declares a projection an empty document does not satisfy: ${missing} is required but absent`,
    );
  }
}

/**
 * The first path in a projection an empty object cannot supply, or `undefined` when it admits `{}`.
 *
 * @remarks
 * This answers the same question `validateJson` would, but the schema zone may not reach the
 * runtime one, so the two change together.
 */
function requiredPath(projection: ValidatorJSON, path: string): string | undefined {
  if (projection.type !== "object") return undefined;
  for (const [name, child] of Object.entries(projection.value)) {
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
