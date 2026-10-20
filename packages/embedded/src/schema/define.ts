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
  ValidatorJSON,
  VId,
  VObject,
} from "convex/values";
import componentSchema from "../component/schema";
import { Annotated, fieldMeta, validatorJson, type EmbeddedMergeValidator } from "./meta";
import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { canonicalText, omitFields } from "../lib/hash";
import type { StoreSchema, TableDef } from "../storage/types";

/** Placement assigned to a table materialized by an embedded client. */
export type EmbeddedTablePlacement = "replicated" | "local";

/** Phantom marker used to preserve a table's embedded placement through type inference. */
export interface EmbeddedTableValidator<Placement extends EmbeddedTablePlacement> {
  readonly __embeddedTablePlacement: Placement;
}

type EmbeddedFields = Record<string, GenericValidator>;
type PlacedTable<
  Fields extends EmbeddedFields,
  Placement extends EmbeddedTablePlacement,
> = TableDefinition<VObject<ObjectType<Fields>, Fields> & EmbeddedTableValidator<Placement>>;

/**
 * Declares a table replicated between the device and hosted Convex.
 *
 * @typeParam DocumentSchema The table's Convex field validator map.
 * @param documentSchema The table's Convex field validators.
 * @returns A replicated table definition accepted by {@link defineEmbeddedSchema}.
 */
export function replicatedTable<DocumentSchema extends EmbeddedFields>(
  documentSchema: DocumentSchema,
): PlacedTable<DocumentSchema, "replicated"> {
  return EmbeddedSchema.mark(defineTable(documentSchema), "replicated");
}

/**
 * Declares a table stored only on the device.
 *
 * @typeParam DocumentSchema The table's Convex field validator map.
 * @param documentSchema The table's Convex field validators.
 * @returns A device-local table definition accepted by {@link defineEmbeddedSchema}.
 */
export function localTable<DocumentSchema extends EmbeddedFields>(
  documentSchema: DocumentSchema,
): PlacedTable<DocumentSchema, "local"> {
  return EmbeddedSchema.mark(defineTable(documentSchema), "local");
}

type SourceTableTypes<Schema> = Schema extends EmbeddedSchema<infer Tables> ? Tables : never;
type IsCollaborative<Value> = Value extends EmbeddedMergeValidator ? true : false;
type TableFields<Table> =
  Table extends TableDefinition<
    VObject<unknown, infer Fields, OptionalProperty, string>,
    GenericTableIndexes,
    GenericTableSearchIndexes,
    GenericTableVectorIndexes
  >
    ? Fields
    : never;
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
type ProjectTable<Table, Fields extends EmbeddedFields> =
  Table extends TableDefinition<
    GenericValidator,
    infer Indexes,
    infer SearchIndexes,
    infer VectorIndexes
  >
    ? TableDefinition<VObject<ObjectType<Fields>, Fields>, Indexes, SearchIndexes, VectorIndexes>
    : never;
type HostedTables<Tables extends GenericSchema> = {
  [
    Name in keyof Tables as TablePlacementType<Tables[Name]> extends "local" ? never : Name
  ]: TablePlacementType<Tables[Name]> extends "replicated"
    ? ProjectTable<Tables[Name], ServerFields<TableFields<Tables[Name]>>>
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
 * Hosted Convex data model derived from an embedded schema.
 *
 * @typeParam Schema The embedded schema definition.
 */
export type ServerDataModel<Schema extends EmbeddedSchema> = DataModelFromSchemaDefinition<
  SchemaDefinition<HostedTables<SourceTableTypes<Schema>>, true>
>;
/**
 * Device-visible data model containing replicated fields and tables.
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

/** Complete placement and storage interpretation of an embedded application schema. */
export interface EmbeddedSchemaAnalysis {
  placements: EmbeddedSchemaPlacements;
  storeSchema: StoreSchema;
  /** The device store layout the runtime opens: the application's tables and the component's. */
  runtimeStoreSchema: StoreSchema;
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
    const fields = objectFields(table, placement === "local" ? "localTable" : "replicatedTable");
    for (const [field, validator] of Object.entries(fields)) {
      const meta = fieldMeta.decode(validator);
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

  /** The embedded component's own store layout, as the device runtime materializes it. */
  static get component(): StoreSchema {
    return layout(new EmbeddedSchema(componentSchema.tables, undefined, "replicated")).store;
  }

  // `doc` and `id` are Convex's own `SchemaDefinition` members; a name outside the schema refuses
  // as Convex's would.
  doc<Name extends string>(name: Name): DocValidator<Name, TableDefinition["validator"]> {
    return docValidator(name, hostedTable(this.tables, name));
  }

  id<Name extends string>(name: Name): VId<GenericId<Name>> {
    hostedTable(this.tables, name);
    return v.id(name);
  }

  /** The hosted schema's JSON, as Convex reads it at deploy. */
  export(): string {
    const hosted = defineSchema(this.tables, { schemaValidation: this.schemaValidation });
    return exportDefinition<string>(hosted);
  }

  /** The device store layout the runtime opens: the application's tables and the component's. */
  get runtime(): StoreSchema {
    const component = EmbeddedSchema.component.tables.map((table) => {
      const indexed = new Set(table.indexes.flatMap((index) => index.columns ?? index.fields));
      const physical = {
        ...table,
        columns: table.columns.filter((column) => indexed.has(column.name)),
        name: `__e_${table.name}`,
      };
      assertPhysicalIdentifiers(physical);
      return physical;
    });
    const { store } = layout(this);
    const tables = [...store.tables, ...component];
    return { ...store, hash: schemaFingerprint({ tables }), tables };
  }

  /** The placement and storage products the bundler serializes into the application artifact. */
  get analysis(): EmbeddedSchemaAnalysis {
    const runtime = (): StoreSchema => this.runtime;
    return {
      placements: layout(this).placements,
      storeSchema: layout(this).store,
      // A device's functions read the placements alone: the runtime layout builds the component's
      // schema, which only the bundler and the worker read.
      get runtimeStoreSchema() {
        return runtime();
      },
      tables: [
        ...layout(this).placements.replicatedTables,
        ...layout(this).placements.localTables,
      ].sort(),
    };
  }
}

function hostedTable(tables: GenericSchema, name: string): TableDefinition {
  const table = tables[name];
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
  store: StoreSchema;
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

  get store(): StoreSchema {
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
  // A device's store never reads the hash (its core takes the pack manifest's), and spelling it is
  // a SHA-256 in the interpreted engine, so it is spelled at its first read.
  let hash: string | undefined;
  return {
    hosted,
    placements,
    store: {
      get hash() {
        return (hash ??= schemaFingerprint({ tables: stored }));
      },
      tables: stored,
    },
  };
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
 * Defines a Convex schema with replicated and device-local table placement.
 *
 * @typeParam Tables The application table definitions.
 * @param tables Table definitions created with {@link replicatedTable}, {@link localTable}, or
 * ordinary hosted Convex tables.
 * @param options Standard Convex schema options.
 * @returns The schema consumed by embedded platform clients and component configuration.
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

/** @internal */
export function projectWireDoc<T extends Record<string, unknown>>(
  placements: EmbeddedSchemaPlacements,
  table: string,
  document: T,
): T {
  const merge = placements.merge[table];
  return merge === undefined ? document : omitFields(document, merge);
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
  const fields = objectFields(table, name);
  const searched = new Set(exported.searchIndexes.map(({ searchField }) => searchField));
  let result: TableDefinition = defineTable(serverFields(fields, searched));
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
  if (staged.kind !== "object")
    throw new EmbeddedDefinitionError(`${name} must stage an object field map`);
  return result.staged(v.object(serverFields(staged.fields, searched)));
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

function objectFields(table: TableDefinition, name: string): Record<string, GenericValidator> {
  const fields = tryObjectFields(table);
  if (fields === undefined)
    throw new EmbeddedDefinitionError(`${name} must use an object field map`);
  return fields;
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

function schemaFingerprint(schema: unknown): string {
  return Hex.encode(new Hasher(Domain.SCHEMA).text(canonicalText(schema)).finish());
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

function assertPhysicalIdentifiers(table: TableDef): void {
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
