/**
 * Shared schema types and schema conversion helpers for embedded Convex.
 *
 * @remarks
 * Embedded schemas explicitly describe which tables and fields are replicated,
 * remote-only, or device-only.
 *
 * @packageDocumentation
 */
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
  VOptional,
} from "convex/values";
import componentSchema from "../component/schema";
import {
  Annotated,
  fieldMeta,
  validatorJson,
  type EmbeddedMergeMeta,
  type EmbeddedMergeValidator,
  type EmbeddedValidator,
} from "./meta";
import { sha256Text } from "../lib/sha";
import { omitFields, sortJson } from "../lib/hash";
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
type ValidatorPlacement<Value> =
  Value extends EmbeddedValidator<infer Placement> ? Placement : "replicated";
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
    Field in keyof Fields as IsCollaborative<Fields[Field]> extends true
      ? never
      : ValidatorPlacement<Fields[Field]> extends "local"
        ? never
        : Field
  ]: Fields[Field];
};
type ReplicatedFields<Fields extends EmbeddedFields> = {
  [
    Field in keyof Fields as ValidatorPlacement<Fields[Field]> extends "replicated" ? Field : never
  ]: Fields[Field];
};
type DeviceValidatorFields<Fields extends EmbeddedFields> = {
  [
    Field in keyof Fields as ValidatorPlacement<Fields[Field]> extends "remote" ? never : Field
  ]: ValidatorPlacement<Fields[Field]> extends "local"
    ? Fields[Field] extends GenericValidator
      ? VOptional<Fields[Field]>
      : never
    : Fields[Field];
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
  ]: ProjectTable<Tables[Name], ReplicatedFields<TableFields<Tables[Name]>>>;
};
type DeviceTables<Tables extends GenericSchema> = {
  [
    Name in keyof Tables as TablePlacementType<Tables[Name]> extends "local" | "replicated"
      ? Name
      : never
  ]: TablePlacementType<Tables[Name]> extends "local"
    ? Tables[Name]
    : ProjectTable<Tables[Name], DeviceValidatorFields<TableFields<Tables[Name]>>>;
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
/** Field names grouped by their embedded replication and merge behavior. */
export interface EmbeddedFieldPlacements {
  merge: string[];
  replicated: string[];
  remote: string[];
  local: string[];
}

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
  fields: Record<string, EmbeddedFieldPlacements>;
  indexes: Record<string, EmbeddedIndexPlacements>;
  validators: Record<string, Record<string, ValidatorJSON>>;
}

/** Complete placement and storage interpretation of an embedded application schema. */
export interface EmbeddedSchemaAnalysis {
  placements: EmbeddedSchemaPlacements;
  storageIdPaths: Record<string, string[]>;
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
  readonly tables: HostedTables<Tables>;
  readonly strictTableNameTypes = true;
  readonly schemaValidation: boolean;
  readonly placements: EmbeddedSchemaPlacements = {
    fields: {},
    indexes: {},
    localTables: [],
    remoteTables: [],
    replicatedTables: [],
    validators: {},
  };
  /** The collaborative fields of each device table. */
  readonly mergeFields: Record<string, MergeField[]> = {};
  /** The device store layout of the application's tables. */
  readonly store: StoreSchema;
  readonly storageIdPaths: Record<string, string[]> = {};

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
    const hosted: GenericSchema = {};
    const stored: TableDef[] = [];
    for (const [name, table] of Object.entries(tables)) {
      const marked = tableMark.decode(table);
      const placement = marked ?? unmarked;
      this.placements[`${placement}Tables`].push(name);
      const merge = mergeFieldsForValidator(table.validator);
      if (merge.length > 0) this.mergeFields[name] = merge;
      const fields: EmbeddedFieldPlacements = {
        merge: merge.map(({ field }) => field).sort(),
        local: [],
        remote: [],
        replicated: [],
      };
      const validators: Record<string, ValidatorJSON> = {};
      for (const [field, validator] of Object.entries(
        placement === "remote" ? {} : (tryObjectFields(table) ?? {}),
      )) {
        const meta = fieldMeta.decode(validator);
        if (meta?.placement !== "replicated") fields[meta?.placement ?? "replicated"].push(field);
        validators[field] = validatorJson(validator);
      }
      const exported = exportDefinition<ExportedTableDefinition>(table);
      const indexes: EmbeddedIndexPlacements = { local: [], remote: [], replicated: [] };
      // The device store evaluates plain indexes over replicated fields; every other index kind,
      // and any index reading a remote field, is the deployment's alone.
      for (const index of exportedIndexes(exported)) {
        const remote =
          index.kind !== "database" ||
          index.paths.some((path) => fields.remote.includes(root(path)));
        indexes[placement === "replicated" ? (remote ? "remote" : "replicated") : placement].push(
          index.name,
        );
      }
      for (const list of [
        fields.local,
        fields.remote,
        fields.replicated,
        ...Object.values(indexes),
      ])
        list.sort();
      this.placements.fields[name] = fields;
      this.placements.validators[name] = validators;
      this.placements.indexes[name] = indexes;
      if (placement !== "local") {
        hosted[name] = marked === "replicated" ? projectTableForServer(name, table) : table;
      }
      if (placement === "remote") continue;
      const document =
        placement === "replicated"
          ? projectValidator(exported.documentType, [...fields.remote, ...fields.local])
          : exported.documentType;
      const paths = storageIdPaths(document, "");
      if (paths.length > 0) this.storageIdPaths[name] = [...new Set(paths)].sort();
      stored.push(
        storeTable(
          name,
          placement,
          exported,
          document,
          indexes.remote,
          merge,
          fields.local.flatMap((field) => {
            const validator = validators[field];
            return validator === undefined ? [] : [{ field, validator }];
          }),
        ),
      );
    }
    for (const list of [
      this.placements.localTables,
      this.placements.remoteTables,
      this.placements.replicatedTables,
    ]) {
      list.sort();
    }
    // The hosted record is built by placement one table at a time; the mapped type over `Tables`
    // is what that loop computes.
    this.tables = hosted as HostedTables<Tables>;
    this.store = { hash: schemaFingerprint({ tables: stored }), tables: stored };
    schemaMark.write(this, this);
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
        throw new Error(`localTable field ${field} cannot use an e.* annotation`);
      }
      if (hasNestedEmbeddedAnnotation(validator)) {
        throw new Error(`embedded field annotation must be top-level: ${field}`);
      }
    }
    return tableMark.write(table, placement);
  }

  /** The embedded component's own store layout, as the device runtime materializes it. */
  static get component(): StoreSchema {
    return new EmbeddedSchema(componentSchema.tables, undefined, "replicated").store;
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
    const tables = [...this.store.tables, ...component];
    return { ...this.store, hash: schemaFingerprint({ tables }), tables };
  }

  /** The placement and storage products the bundler serializes into the application artifact. */
  get analysis(): EmbeddedSchemaAnalysis {
    return {
      placements: this.placements,
      storageIdPaths: this.storageIdPaths,
      storeSchema: this.store,
      runtimeStoreSchema: this.runtime,
      tables: [...this.placements.replicatedTables, ...this.placements.localTables].sort(),
    };
  }
}

function hostedTable(tables: GenericSchema, name: string): TableDefinition {
  const table = tables[name];
  if (table === undefined) {
    throw new Error(
      `Table "${name}" is not in this schema. Tables in this schema: ${Object.keys(tables).join(", ")}`,
    );
  }
  return table;
}

const schemaMark = new Annotated<EmbeddedSchema>("convex-embedded:schema");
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
    throw new Error(`Replicated functions cannot access non-replicated table ${table}.`);
  }
}

/** @internal */
export function assertReplicatedIndex(
  placements: EmbeddedSchemaPlacements,
  table: string,
  index: unknown,
): void {
  if (typeof index === "string" && placements.indexes[table]?.remote.includes(index) === true) {
    throw new Error(`Replicated functions cannot access remote index ${table}.${index}.`);
  }
}

/** @internal */
export function projectWireDoc<T extends Record<string, unknown>>(
  placements: EmbeddedSchemaPlacements,
  table: string,
  document: T,
): T {
  const fields = placements.fields[table];
  return fields === undefined
    ? document
    : omitFields(document, [...fields.remote, ...fields.local, ...fields.merge]);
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
    if (first === undefined) throw new Error(`Index ${index.indexDescriptor} has no fields.`);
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

function root(path: string): string {
  return path.split(".")[0] ?? path;
}

/** The hosted projection of a replicated table: its server fields, every index declared again. */
function projectTableForServer(name: string, table: TableDefinition): TableDefinition {
  const fields = objectFields(table, name);
  const projected = Object.fromEntries(
    Object.entries(fields).filter(([, field]) => {
      const meta = fieldMeta.decode(field);
      return meta?.placement !== "local" && meta?.placement !== "replicated";
    }),
  );
  let result: TableDefinition = defineTable(projected);
  for (const index of exportedIndexes(exportDefinition(table))) {
    for (const field of index.paths) {
      const meta = fieldMeta.decode(fields[root(field)]);
      if (meta?.placement === "local") {
        throw new Error(`index ${name}.${index.name} cannot contain local field ${field}`);
      }
      if (meta?.placement === "replicated") {
        throw new Error(
          `index ${name}.${index.name} cannot contain collaborative field ${field}; index an explicit derived field instead`,
        );
      }
    }
    result = index.declare(result);
  }
  return result;
}

function objectFields(table: TableDefinition, name: string): Record<string, GenericValidator> {
  const fields = tryObjectFields(table);
  if (fields === undefined) throw new Error(`${name} must use an object field map`);
  return fields;
}

function tryObjectFields(table: TableDefinition): Record<string, GenericValidator> | undefined {
  const { validator } = table;
  return validator.kind === "object" ? validator.fields : undefined;
}

function hasNestedEmbeddedAnnotation(validator: GenericValidator): boolean {
  const seen = new WeakSet<object>();
  const visit = (value: unknown, root: boolean): boolean => {
    if (typeof value !== "object" || value === null || seen.has(value)) return false;
    seen.add(value);
    const meta = fieldMeta.decode(value);
    if (!root && meta !== undefined) return true;
    for (const child of Object.values(value)) {
      if (typeof child === "function") continue;
      if (visit(child, false)) return true;
    }
    return false;
  };
  return visit(validator, true);
}

// An `e.*` annotation is top-level, so a projected field is a top-level key of the table object.
function projectValidator(validator: ValidatorJSON, omitted: readonly string[]): ValidatorJSON {
  if (validator.type !== "object") return validator;
  return { ...validator, value: omitFields(validator.value, omitted) };
}

/** Convex keeps `export()` off its declared surface; the definition's own method prints it. */
function exportDefinition<Shape>(definition: object): Shape {
  const method: unknown = Reflect.get(definition, "export");
  if (typeof method !== "function") throw new Error("definition has no export()");
  return method.call(definition);
}

function schemaFingerprint(schema: unknown): string {
  return sha256Text(JSON.stringify(sortJson(schema)));
}

/** The device store's layout of one table: its indexed columns and the indexes over them. */
function storeTable(
  name: string,
  placement: EmbeddedTablePlacement,
  exported: ExportedTableDefinition,
  document: ValidatorJSON,
  remoteIndexes: readonly string[],
  mergeFields: MergeField[],
  localFields: TableDef["localFields"],
): TableDef {
  const unsupported = exportedIndexes(exported).find(
    (index) => index.kind !== "database" && !remoteIndexes.includes(index.name),
  );
  if (unsupported) {
    throw new Error(`embedded storage does not support ${unsupported.kind} indexes on ${name}`);
  }
  const merge = new Set(mergeFields.map((field) => field.field));
  const indexes = [
    ...exported.indexes
      .filter((index) => !remoteIndexes.includes(index.indexDescriptor))
      .map((index) => {
        if (index.indexDescriptor === "by_id" || index.indexDescriptor === "by_creation_time") {
          throw new Error(`index name ${name}.${index.indexDescriptor} is reserved`);
        }
        const collaborative = index.fields.find((field) => merge.has(root(field)));
        if (collaborative !== undefined) {
          throw new Error(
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
  const columns = new Map<string, string>();
  const column = (field: string): string => {
    if (field === "_id") return "id";
    if (field === "_creationTime") return "creation_time_ms";
    const known = columns.get(field);
    if (known !== undefined) return known;
    if (!declaresPath(document, field.split("."))) {
      throw new Error(`index field ${name}.${field} is not present in the table schema`);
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
    ...(placement === "local"
      ? { placement: "device" }
      : { placement: "replicated", ...(localFields?.length ? { localFields } : {}) }),
  };
  stored.columns = [...columns].map(([field, named]) => ({ name: named, field }));
  assertPhysicalIdentifiers(stored);
  return stored;
}

function assertPhysicalIdentifiers(table: TableDef): void {
  for (const identifier of [
    `doc__${table.name}`,
    ...table.indexes.map((index) => `ix__${table.name}__${index.name}`),
  ]) {
    if (!/^[A-Za-z_][A-Za-z0-9_]{0,63}$/.test(identifier)) {
      throw new Error(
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

/** The paths under `prefix` where `validator` stores a `_storage` id. */
function storageIdPaths(validator: ValidatorJSON, prefix: string): string[] {
  return [...storageIdPathKinds(validator, prefix)]
    .filter(([, kinds]) => kinds.has("storage"))
    .map(([path]) => path);
}

/**
 * Every path under `prefix` that can hold a string, by whether that string is a `_storage` id or
 * an ordinary one; a union branch that admits both at one path is refused, since the file
 * reference counter could not tell them apart.
 */
function storageIdPathKinds(
  validator: ValidatorJSON,
  prefix: string,
  paths = new Map<string, Set<"storage" | "string">>(),
): Map<string, Set<"storage" | "string">> {
  const add = (kind: "storage" | "string") => {
    if (prefix.length > 0) paths.set(prefix, (paths.get(prefix) ?? new Set()).add(kind));
  };
  switch (validator.type) {
    case "id":
      add(validator.tableName === "_storage" ? "storage" : "string");
      break;
    case "string":
    case "any":
      add("string");
      break;
    case "literal":
      if (typeof validator.value === "string") add("string");
      break;
    case "array":
      storageIdPathKinds(validator.value, `${prefix}[]`, paths);
      break;
    case "record":
      storageIdPathKinds(validator.values.fieldType, `${prefix}{}`, paths);
      break;
    case "object":
      for (const [field, child] of Object.entries(validator.value)) {
        const escaped = field.replace(/[.\\[\]{}]/g, (char) => `\\${char}`);
        storageIdPathKinds(
          child.fieldType,
          prefix.length === 0 ? escaped : `${prefix}.${escaped}`,
          paths,
        );
      }
      break;
    case "union": {
      const branches = new Map<string, Set<"storage" | "string">>();
      for (const member of validator.value) storageIdPathKinds(member, prefix, branches);
      for (const [path, kinds] of branches) {
        if (kinds.has("storage") && kinds.has("string")) {
          throw new Error(
            `storage id path ${path} is ambiguous: a union branch can store an ordinary string at the same path`,
          );
        }
        for (const kind of kinds) paths.set(path, (paths.get(path) ?? new Set()).add(kind));
      }
    }
  }
  return paths;
}

function mergeFieldsForValidator(validator: GenericValidator): MergeField[] {
  if (validator.kind !== "object") return [];
  return Object.entries(validator.fields).flatMap(([field, child]) => {
    const meta = fieldMeta.decode(child);
    if (meta?.placement !== "replicated") return [];
    if (meta.merge.kind === "doc") assertEmptyDocument(field, meta.merge.projection);
    assertNoStorageId(field, meta.merge);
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
    throw new Error(
      `Collaborative document field ${field} declares a projection an empty document does not satisfy: ${missing} is required but absent`,
    );
  }
}

/**
 * A collaborative field has no hosted-row representation, so the file reference counter — which
 * diffs storage ids across a plain row's before and after images — can never see a reference
 * declared inside one. The count stays at zero for a file the document still points at, and
 * `file.remove` accepts it. Refuse the declaration where it is written rather than lose the bytes
 * later; only `doc` and `set` can carry one, since `text` is a string and `count` a number.
 */
function assertNoStorageId(field: string, merge: EmbeddedMergeMeta): void {
  const declared =
    merge.kind === "doc" ? merge.projection : merge.kind === "set" ? merge.member : undefined;
  if (declared === undefined) return;
  const [path] = storageIdPaths(declared, field);
  if (path !== undefined) {
    throw new Error(
      `Collaborative field ${field} declares a storage id at ${path}: a file referenced only from ` +
        `collaborative state is never counted and can be removed while the document still points ` +
        `at it. Hold the storage id in a plain replicated field.`,
    );
  }
}

/**
 * The first path in a projection an empty object cannot supply, or `undefined` when it admits `{}`.
 *
 * @remarks
 * This answers the same question `validateJson` would, but the schema zone may not reach the
 * runtime one. `tests/unit/placement.ts` pins the two against each other so they cannot drift.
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
