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
  Infer,
  ObjectFieldType,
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
  type EmbeddedFieldPlacement,
  type EmbeddedValidator,
} from "./meta";
import { sha256Text } from "../lib/sha";
import { omitFields, sortJson } from "../lib/hash";
import type { StoreSchema } from "../storage/types";

/** Placement assigned to a table materialized by an embedded client. */
export type EmbeddedTablePlacement = "replicated" | "local";

/** Phantom marker used to preserve a table's embedded placement through type inference. */
export interface EmbeddedTableValidator<Placement extends EmbeddedTablePlacement> {
  readonly __embeddedTablePlacement: Placement;
}

/**
 * A replicated table definition for {@link defineEmbeddedSchema}.
 *
 * @typeParam DocumentType The table's object validator.
 * @typeParam Indexes Declared Convex indexes.
 * @typeParam SearchIndexes Declared Convex search indexes.
 * @typeParam VectorIndexes Declared Convex vector indexes.
 */
export type EmbeddedTableDefinition<
  DocumentType extends GenericValidator = GenericValidator,
  Indexes extends GenericTableIndexes = {},
  SearchIndexes extends GenericTableSearchIndexes = {},
  VectorIndexes extends GenericTableVectorIndexes = {},
> = TableDefinition<
  DocumentType & EmbeddedTableValidator<"replicated">,
  Indexes,
  SearchIndexes,
  VectorIndexes
>;

/**
 * A device-local table definition excluded from hosted replication.
 *
 * @typeParam DocumentType The table's object validator.
 * @typeParam Indexes Declared device-local indexes.
 * @typeParam SearchIndexes Declared device-local search indexes.
 * @typeParam VectorIndexes Declared device-local vector indexes.
 */
export type LocalTableDefinition<
  DocumentType extends GenericValidator = GenericValidator,
  Indexes extends GenericTableIndexes = {},
  SearchIndexes extends GenericTableSearchIndexes = {},
  VectorIndexes extends GenericTableVectorIndexes = {},
> = TableDefinition<
  DocumentType & EmbeddedTableValidator<"local">,
  Indexes,
  SearchIndexes,
  VectorIndexes
>;

type EmbeddedFields = Record<string, GenericValidator>;

/**
 * Declares a table replicated between the device and hosted Convex.
 *
 * @typeParam DocumentSchema The table's Convex field validator map.
 * @param documentSchema The table's Convex field validators.
 * @returns A replicated table definition accepted by {@link defineEmbeddedSchema}.
 */
export function replicatedTable<DocumentSchema extends EmbeddedFields>(
  documentSchema: DocumentSchema,
): EmbeddedTableDefinition<VObject<ObjectType<DocumentSchema>, DocumentSchema>> {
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
): LocalTableDefinition<VObject<ObjectType<DocumentSchema>, DocumentSchema>> {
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
type WireFields<Fields extends EmbeddedFields> = {
  [
    Field in keyof Fields as IsCollaborative<Fields[Field]> extends true
      ? never
      : ValidatorPlacement<Fields[Field]> extends "replicated"
        ? Field
        : never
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
type RootFieldPath<Path> = Path extends `${infer Root}.${string}` ? Root : Path;
type IsRemoteFieldPath<Fields extends EmbeddedFields, Path> = Path extends unknown
  ? RootFieldPath<Path> extends keyof Fields
    ? ValidatorPlacement<Fields[RootFieldPath<Path>]> extends "remote"
      ? true
      : false
    : false
  : never;
type HasRemoteFieldPath<Fields extends EmbeddedFields, Paths> = true extends (
  Paths extends readonly (infer Path)[]
    ? IsRemoteFieldPath<Fields, Path>
    : IsRemoteFieldPath<Fields, Paths>
)
  ? true
  : false;
type DeviceIndexes<Indexes, Fields extends EmbeddedFields> = {
  [
    Name in keyof Indexes as HasRemoteFieldPath<Fields, Indexes[Name]> extends true ? never : Name
  ]: Indexes[Name];
};
type DeviceSearchIndexes<Indexes, Fields extends EmbeddedFields> = {
  [
    Name in keyof Indexes as Indexes[Name] extends {
      searchField: infer SearchField;
      filterFields: infer FilterFields;
    }
      ? HasRemoteFieldPath<Fields, SearchField | FilterFields> extends true
        ? never
        : Name
      : Name
  ]: Indexes[Name];
};
type DeviceVectorIndexes<Indexes, Fields extends EmbeddedFields> = {
  [
    Name in keyof Indexes as Indexes[Name] extends {
      vectorField: infer VectorField;
      filterFields: infer FilterFields;
    }
      ? HasRemoteFieldPath<Fields, VectorField | FilterFields> extends true
        ? never
        : Name
      : Name
  ]: Indexes[Name];
};
type ProjectTable<
  Table,
  Fields extends EmbeddedFields,
  RemoveRemoteIndexes extends boolean = false,
> =
  Table extends TableDefinition<
    GenericValidator,
    infer Indexes,
    infer SearchIndexes,
    infer VectorIndexes
  >
    ? TableDefinition<
        VObject<ObjectType<Fields>, Fields>,
        RemoveRemoteIndexes extends true ? DeviceIndexes<Indexes, TableFields<Table>> : Indexes,
        RemoveRemoteIndexes extends true
          ? DeviceSearchIndexes<SearchIndexes, TableFields<Table>>
          : SearchIndexes,
        RemoveRemoteIndexes extends true
          ? DeviceVectorIndexes<VectorIndexes, TableFields<Table>>
          : VectorIndexes
      >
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
  ]: ProjectTable<Tables[Name], ReplicatedFields<TableFields<Tables[Name]>>, true>;
};
type DeviceTables<Tables extends GenericSchema> = {
  [
    Name in keyof Tables as TablePlacementType<Tables[Name]> extends "local" | "replicated"
      ? Name
      : never
  ]: TablePlacementType<Tables[Name]> extends "local"
    ? Tables[Name]
    : ProjectTable<Tables[Name], DeviceValidatorFields<TableFields<Tables[Name]>>, true>;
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
type LocalFieldValues<Fields extends EmbeddedFields> = {
  [
    Field in keyof Fields as ValidatorPlacement<Fields[Field]> extends "local" ? Field : never
  ]?: Infer<Fields[Field]>;
};
type DocumentSystemFields<Name extends string> = {
  _creationTime: number;
  _id: GenericId<Name>;
};
type TableDocument<
  Name extends string,
  Fields extends EmbeddedFields,
> = DocumentSystemFields<Name> & ObjectType<Fields>;
type DeviceDocument<
  Name extends string,
  Fields extends EmbeddedFields,
> = DocumentSystemFields<Name> & ObjectType<ReplicatedFields<Fields>> & LocalFieldValues<Fields>;

/**
 * Hosted document shapes projected from an embedded schema.
 *
 * @typeParam Schema The embedded schema definition.
 */
export type ServerModel<Schema extends EmbeddedSchema> = {
  [
    Name in keyof SourceTableTypes<Schema> as TablePlacementType<
      SourceTableTypes<Schema>[Name]
    > extends "local"
      ? never
      : Name
  ]: TableDocument<Name & string, ServerFields<TableFields<SourceTableTypes<Schema>[Name]>>>;
};

/**
 * Replicated document shapes carried across the embedded wire.
 *
 * @typeParam Schema The embedded schema definition.
 */
export type WireModel<Schema extends EmbeddedSchema> = {
  [
    Name in keyof SourceTableTypes<Schema> as TablePlacementType<
      SourceTableTypes<Schema>[Name]
    > extends "replicated"
      ? Name
      : never
  ]: TableDocument<Name & string, WireFields<TableFields<SourceTableTypes<Schema>[Name]>>>;
};

/**
 * Document shapes materialized by an embedded client.
 *
 * @typeParam Schema The embedded schema definition.
 */
export type DeviceModel<Schema extends EmbeddedSchema> = {
  [
    Name in keyof SourceTableTypes<Schema> as TablePlacementType<
      SourceTableTypes<Schema>[Name]
    > extends "local" | "replicated"
      ? Name
      : never
  ]: TablePlacementType<SourceTableTypes<Schema>[Name]> extends "local"
    ? TableDocument<Name & string, TableFields<SourceTableTypes<Schema>[Name]>>
    : DeviceDocument<Name & string, TableFields<SourceTableTypes<Schema>[Name]>>;
};

type AnalyzableSchema = SchemaDefinition<GenericSchema, boolean>;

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
  tables: string[];
}

export type MergeField = NonNullable<StoreSchema["tables"][number]["mergeFields"]>[number];

/**
 * A Convex schema annotated with table and field placement metadata.
 *
 * @remarks
 * Pass the default export from a Convex `schema.ts` module to the Node client or worker
 * runtime. It is also the schema Convex deploys: `tables` and `export()` carry the hosted
 * projection, with local tables dropped and replicated tables reduced to their server fields.
 *
 * @example
 * ```ts
 * // `schema` is your app's Convex schema definition
 * const client = new ConvexEmbeddedClient({ schema, modules, path: "local.db" });
 * await client.open();
 * ```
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
  readonly placements: EmbeddedSchemaPlacements;
  /** The collaborative fields of each device table, by dotted path. */
  readonly mergeFields: Readonly<Record<string, MergeField[]>>;
  /** Placement and storage products of the device tables. */
  readonly analysis: EmbeddedSchemaAnalysis;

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
    const placement = (table: TableDefinition): EmbeddedTablePlacement | "remote" =>
      tableMark.decode(table) ?? unmarked;
    const hosted: GenericSchema = {};
    for (const [name, table] of Object.entries(tables)) {
      const marked = tableMark.decode(table);
      if (marked === "local") continue;
      hosted[name] = marked === "replicated" ? projectTableForServer(name, table) : table;
    }
    // The hosted record is built by placement one table at a time; the mapped type over `Tables`
    // is what that loop computes.
    this.tables = hosted as HostedTables<Tables>;
    this.schemaValidation = options?.schemaValidation ?? true;
    this.placements = analyzePlacement(tables, placement);
    this.mergeFields = Object.fromEntries(
      Object.entries(tables).flatMap(([name, table]) => {
        const fields = mergeFieldsForValidator(table.validator);
        return fields.length ? [[name, fields]] : [];
      }),
    );
    this.analysis = analyze(tables, this.placements, this.mergeFields);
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
    validateTableFields(table, placement);
    return tableMark.write(table, placement);
  }

  /** The validator for whole documents of a hosted table, as Convex's `schema.doc` gives. */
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

  /** The device store layout of the application's tables. */
  get store(): StoreSchema {
    return this.analysis.storeSchema;
  }

  /** The device store layout the runtime opens: the application's tables and the component's. */
  get runtime(): StoreSchema {
    return runtimeStoreSchema(this.store);
  }
}

/** The hosted table `name` names, with Convex's own refusal for a name outside the schema. */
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

function analyzePlacement(
  tables: GenericSchema,
  placementOf: (table: TableDefinition) => EmbeddedTablePlacement | "remote",
): EmbeddedSchemaPlacements {
  {
    const placements: EmbeddedSchemaPlacements = {
      fields: {},
      indexes: {},
      localTables: [],
      remoteTables: [],
      replicatedTables: [],
      validators: {},
    };
    for (const [name, table] of Object.entries(tables)) {
      const placement = placementOf(table);
      if (placement === "local") placements.localTables.push(name);
      else if (placement === "replicated") placements.replicatedTables.push(name);
      else placements.remoteTables.push(name);

      const fields = placement === "remote" ? {} : (tryObjectFields(table) ?? {});
      const fieldPlacement: EmbeddedFieldPlacements = {
        merge: [],
        local: [],
        remote: [],
        replicated: [],
      };
      const validators: Record<string, ValidatorJSON> = {};
      for (const [field, validator] of Object.entries(fields)) {
        const meta = fieldMeta.decode(validator);
        if (meta?.placement === "replicated") fieldPlacement.merge.push(field);
        else fieldPlacement[meta?.placement ?? "replicated"].push(field);
        validators[field] = validatorJson(validator);
      }
      fieldPlacement.merge = mergeFieldsForValidator(table.validator).map(({ field }) => field);
      for (const values of Object.values(fieldPlacement)) values.sort();
      placements.fields[name] = fieldPlacement;
      placements.validators[name] = validators;

      const indexes: EmbeddedIndexPlacements = { local: [], remote: [], replicated: [] };
      const classifyIndex = (name: string, paths: readonly string[]) => {
        if (placement === "local") indexes.local.push(name);
        else if (placement === "remote") indexes.remote.push(name);
        else {
          const roots = paths.map((field) => field.split(".")[0] ?? field);
          const indexPlacement: EmbeddedFieldPlacement = roots.some((field) =>
            fieldPlacement.remote.includes(field),
          )
            ? "remote"
            : "replicated";
          indexes[indexPlacement].push(name);
        }
      };
      const exported = exportDefinition<ExportedTableDefinition>(table);
      for (const index of [...exported.indexes, ...exported.stagedDbIndexes]) {
        classifyIndex(index.indexDescriptor, index.fields);
      }
      for (const index of [...exported.searchIndexes, ...exported.stagedSearchIndexes]) {
        classifyIndex(index.indexDescriptor, [index.searchField, ...index.filterFields]);
      }
      for (const index of [...exported.vectorIndexes, ...exported.stagedVectorIndexes]) {
        classifyIndex(index.indexDescriptor, [index.vectorField, ...index.filterFields]);
      }
      for (const names of Object.values(indexes)) names.sort();
      placements.indexes[name] = indexes;
    }
    for (const list of [
      placements.localTables,
      placements.remoteTables,
      placements.replicatedTables,
    ]) {
      list.sort();
    }
    return placements;
  }
}

function analyze(
  tables: GenericSchema,
  placements: EmbeddedSchemaPlacements,
  mergeFields: Readonly<Record<string, MergeField[]>>,
): EmbeddedSchemaAnalysis {
  const storageIdPaths: Record<string, string[]> = {};
  const localNames = new Set([...placements.replicatedTables, ...placements.localTables]);
  const tableNames = [...localNames].sort();
  const appTables = Object.entries(tables)
    .filter(([name]) => localNames.has(name))
    .map(([tableName, definition]) => {
      const table = { tableName, ...exportDefinition<ExportedTableDefinition>(definition) };
      const fields = fieldPlacements(placements, tableName);
      const document = placements.replicatedTables.includes(tableName)
        ? projectValidator(table.documentType, new Set([...fields.remote, ...fields.local]))
        : table.documentType;
      const paths = storageIdPathsForValidator(document, "");
      if (paths.length > 0) storageIdPaths[tableName] = [...new Set(paths)].sort();
      return storeTable(mergeFields[tableName], table, placements, document);
    });
  return {
    placements,
    storageIdPaths,
    storeSchema: {
      hash: schemaFingerprint({ tables: appTables }),
      tables: appTables,
    },
    tables: tableNames,
  };
}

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
export function fieldPlacements(
  placements: EmbeddedSchemaPlacements,
  table: string,
): EmbeddedFieldPlacements {
  return placements.fields[table] ?? { merge: [], local: [], remote: [], replicated: [] };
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
  return omitFields(document, [
    ...fieldPlacements(placements, table).remote,
    ...fieldPlacements(placements, table).local,
    ...fieldPlacements(placements, table).merge,
  ]);
}

type ExportedTable = ExportedTableDefinition & { tableName: string };

interface ExportedTableDefinition {
  indexes: { indexDescriptor: string; fields: string[] }[];
  stagedDbIndexes: { indexDescriptor: string; fields: string[] }[];
  searchIndexes: { indexDescriptor: string; searchField: string; filterFields: string[] }[];
  stagedSearchIndexes: { indexDescriptor: string; searchField: string; filterFields: string[] }[];
  vectorIndexes: {
    indexDescriptor: string;
    vectorField: string;
    dimensions: number;
    filterFields: string[];
  }[];
  stagedVectorIndexes: {
    indexDescriptor: string;
    vectorField: string;
    dimensions: number;
    filterFields: string[];
  }[];
  documentType: ValidatorJSON;
}

function projectTableForServer(name: string, table: TableDefinition): TableDefinition {
  const fields = objectFields(table, name);
  const projected = Object.fromEntries(
    Object.entries(fields).filter(([, field]) => {
      const meta = fieldMeta.decode(field);
      return meta?.placement !== "local" && meta?.placement !== "replicated";
    }),
  );
  let result: TableDefinition = defineTable(projected);
  const exported = exportDefinition<ExportedTableDefinition>(table);
  for (const index of exported.indexes) {
    assertStoredIndex(name, index.indexDescriptor, index.fields, fields);
    result = result.index(index.indexDescriptor, indexFields(name, index));
  }
  for (const index of exported.stagedDbIndexes) {
    assertStoredIndex(name, index.indexDescriptor, index.fields, fields);
    result = result.index(index.indexDescriptor, {
      fields: indexFields(name, index),
      staged: true,
    });
  }
  for (const index of exported.searchIndexes) {
    assertStoredIndex(
      name,
      index.indexDescriptor,
      [index.searchField, ...index.filterFields],
      fields,
    );
    result = result.searchIndex(index.indexDescriptor, {
      filterFields: index.filterFields,
      searchField: index.searchField,
    });
  }
  for (const index of exported.stagedSearchIndexes) {
    assertStoredIndex(
      name,
      index.indexDescriptor,
      [index.searchField, ...index.filterFields],
      fields,
    );
    result = result.searchIndex(index.indexDescriptor, {
      filterFields: index.filterFields,
      searchField: index.searchField,
      staged: true,
    });
  }
  for (const index of exported.vectorIndexes) {
    assertStoredIndex(
      name,
      index.indexDescriptor,
      [index.vectorField, ...index.filterFields],
      fields,
    );
    result = result.vectorIndex(index.indexDescriptor, {
      dimensions: index.dimensions,
      filterFields: index.filterFields,
      vectorField: index.vectorField,
    });
  }
  for (const index of exported.stagedVectorIndexes) {
    assertStoredIndex(
      name,
      index.indexDescriptor,
      [index.vectorField, ...index.filterFields],
      fields,
    );
    result = result.vectorIndex(index.indexDescriptor, {
      dimensions: index.dimensions,
      filterFields: index.filterFields,
      staged: true,
      vectorField: index.vectorField,
    });
  }
  return result;
}

// A stored index always names at least one field; Convex types that as a non-empty tuple.
function indexFields(
  table: string,
  index: { indexDescriptor: string; fields: string[] },
): [string, ...string[]] {
  const [first, ...rest] = index.fields;
  if (first === undefined)
    throw new Error(`Index ${table}.${index.indexDescriptor} has no fields.`);
  return [first, ...rest];
}

function validateTableFields(table: TableDefinition, placement: EmbeddedTablePlacement): void {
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

function assertStoredIndex(
  table: string,
  index: string,
  fields: readonly string[],
  validators: Record<string, GenericValidator>,
): void {
  for (const field of fields) {
    const [root = field] = field.split(".");
    const meta = fieldMeta.decode(validators[root]);
    if (meta?.placement === "local") {
      throw new Error(`index ${table}.${index} cannot contain local field ${field}`);
    }
    if (meta?.placement === "replicated") {
      throw new Error(
        `index ${table}.${index} cannot contain collaborative field ${field}; index an explicit derived field instead`,
      );
    }
  }
}

function projectValidator(validator: ValidatorJSON, omitted: ReadonlySet<string>): ValidatorJSON {
  return projectValidatorPaths(
    validator,
    [...omitted].map((path) => path.split(".")),
  );
}

function projectValidatorPaths(
  validator: ValidatorJSON,
  paths: readonly (readonly string[])[],
): ValidatorJSON {
  if (validator.type === "union") {
    return {
      ...validator,
      value: validator.value.map((value) => projectValidatorPaths(value, paths)),
    };
  }
  if (validator.type !== "object") return validator;
  const value = Object.fromEntries(
    Object.entries(validator.value).flatMap(([field, descriptor]) => {
      const matching = paths.filter(([head]) => head === field);
      if (matching.some((path) => path.length === 1)) return [];
      const nested = matching.map((path) => path.slice(1)).filter((path) => path.length > 0);
      return [
        [
          field,
          nested.length === 0
            ? descriptor
            : {
                ...descriptor,
                fieldType: projectValidatorPaths(descriptor.fieldType, nested),
              },
        ],
      ];
    }),
  );
  return { ...validator, value };
}

/**
 * Derives the placement and storage products consumed by embedded bundler adapters.
 *
 * @param schema The Convex or embedded schema to analyze.
 * @returns Canonical placement metadata and device storage schema.
 */
export function analyzeEmbeddedSchema(schema: AnalyzableSchema): EmbeddedSchemaAnalysis {
  const embedded =
    EmbeddedSchema.decode(schema) ?? new EmbeddedSchema(schema.tables, undefined, "replicated");
  return embedded.analysis;
}

/** The application's store layout with the component's physical tables added. @internal */
export function runtimeStoreSchema(app: StoreSchema): StoreSchema {
  const prefix = "__e_";
  const component = embeddedComponentStoreSchema().tables.map((table) => {
    const indexes = table.indexes;
    const indexedColumns = new Set(indexes.flatMap((index) => index.columns ?? index.fields));
    const physical = {
      ...table,
      columns: table.columns.filter((column) => indexedColumns.has(column.name)),
      indexes,
      name: `${prefix}${table.name}`,
    };
    assertPhysicalIdentifiers(physical);
    return physical;
  });
  const tables = [...app.tables, ...component];
  return { ...app, hash: schemaFingerprint({ tables }), tables };
}

/** @internal */
export function embeddedComponentStoreSchema(): StoreSchema {
  const schema = new EmbeddedSchema(componentSchema.tables, undefined, "replicated");
  const tables = Object.entries(schema.source).map(([tableName, table]) => ({
    tableName,
    ...exportDefinition<ExportedTableDefinition>(table),
  }));
  return {
    hash: schemaFingerprint({ tables }),
    tables: tables.map((table) =>
      storeTable(schema.mergeFields[table.tableName], table, schema.placements, table.documentType),
    ),
  };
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

function storeTable(
  mergeFields: MergeField[] | undefined,
  table: ExportedTable,
  placements: EmbeddedSchemaPlacements,
  document: ValidatorJSON,
): StoreSchema["tables"][number] {
  rejectUnsupportedIndexes(table, placements);
  const placement = placements.localTables.includes(table.tableName) ? "local" : "replicated";
  const indexPlacements = placements.indexes[table.tableName] ?? {
    local: [],
    remote: [],
    replicated: table.indexes.map((index) => index.indexDescriptor),
  };
  const columns = new Map<string, { field: string }>();
  const columnByField = new Map<string, string>();
  const indexes = [
    ...table.indexes
      .filter((index) => !indexPlacements.remote.includes(index.indexDescriptor))
      .map((index) => userIndex(table, index)),
    { name: "by_id", fields: ["_id"] },
    { name: "by_creation_time", fields: ["_creationTime"] },
  ];
  for (const index of indexes) {
    for (const field of index.fields) {
      if (field === "_id" || field === "_creationTime") continue;
      assertIndexedFieldExists({ ...table, documentType: document }, field);
      const name = columnByField.get(field) ?? columnName(field, columns);
      columns.set(name, { field });
      columnByField.set(field, name);
    }
  }
  const stored = {
    name: table.tableName,
    columns: [...columns.entries()].map(([name, column]) => ({
      name,
      field: column.field === name ? undefined : column.field,
    })),
    ...(mergeFields === undefined ? {} : { mergeFields }),
    document,
    indexes: indexes.map((index) => ({
      name: index.name,
      fields: index.fields,
      columns: index.fields.map((field) => storageColumn(field, columns)),
    })),
    ...(placement !== "local"
      ? {
          ...(fieldPlacements(placements, table.tableName).local.length
            ? {
                localFields: fieldPlacements(placements, table.tableName).local.flatMap((field) => {
                  const validator = placements.validators[table.tableName]?.[field];
                  return validator === undefined ? [] : [{ field, validator }];
                }),
              }
            : {}),
          placement: "replicated" as const,
        }
      : { placement: "device" as const }),
  };
  assertPhysicalIdentifiers(stored);
  return stored;
}

function assertPhysicalIdentifiers(table: StoreSchema["tables"][number]): void {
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

type StorageIdPathKind = "storage" | "string";

function storageIdPathsForValidator(validator: ValidatorJSON, prefix: string): string[] {
  return [...storageIdPathKindsForValidator(validator, prefix)]
    .filter(([, kinds]) => kinds.has("storage"))
    .map(([path]) => path);
}

function storageIdPathKindsForValidator(
  validator: ValidatorJSON,
  prefix: string,
): Map<string, Set<StorageIdPathKind>> {
  const paths = new Map<string, Set<StorageIdPathKind>>();
  collectStorageIdPathKinds(validator, prefix, paths);
  return paths;
}

function collectStorageIdPathKinds(
  validator: ValidatorJSON,
  prefix: string,
  paths: Map<string, Set<StorageIdPathKind>>,
): void {
  if (validator.type === "id") {
    if (prefix.length > 0) {
      addStorageIdPathKind(
        paths,
        prefix,
        validator.tableName === "_storage" ? "storage" : "string",
      );
    }
    return;
  }
  if (validator.type === "string" || validator.type === "any") {
    if (prefix.length > 0) addStorageIdPathKind(paths, prefix, "string");
    return;
  }
  if (validator.type === "literal" && typeof validator.value === "string") {
    if (prefix.length > 0) addStorageIdPathKind(paths, prefix, "string");
    return;
  }
  if (validator.type === "array") {
    collectStorageIdPathKinds(validator.value, `${prefix}[]`, paths);
    return;
  }
  if (validator.type === "record") {
    collectStorageIdPathKinds(validator.values.fieldType, `${prefix}{}`, paths);
    return;
  }
  if (validator.type === "object") {
    for (const [field, child] of Object.entries(validator.value)) {
      collectStorageIdPathKinds(
        child.fieldType,
        prefix.length === 0
          ? encodeStorageIdPathField(field)
          : `${prefix}.${encodeStorageIdPathField(field)}`,
        paths,
      );
    }
    return;
  }
  if (validator.type === "union") {
    const unionPaths = new Map<string, Set<StorageIdPathKind>>();
    for (const member of validator.value) {
      mergeStorageIdPathKinds(unionPaths, storageIdPathKindsForValidator(member, prefix));
    }
    for (const [path, kinds] of unionPaths) {
      if (kinds.has("storage") && kinds.has("string")) {
        throw new Error(
          `storage id path ${path} is ambiguous: a union branch can store an ordinary string at the same path`,
        );
      }
    }
    mergeStorageIdPathKinds(paths, unionPaths);
  }
}

function mergeStorageIdPathKinds(
  target: Map<string, Set<StorageIdPathKind>>,
  source: Map<string, Set<StorageIdPathKind>>,
): void {
  for (const [path, kinds] of source) {
    for (const kind of kinds) addStorageIdPathKind(target, path, kind);
  }
}

function addStorageIdPathKind(
  paths: Map<string, Set<StorageIdPathKind>>,
  path: string,
  kind: StorageIdPathKind,
): void {
  const existing = paths.get(path);
  if (existing === undefined) {
    paths.set(path, new Set([kind]));
    return;
  }
  existing.add(kind);
}

function encodeStorageIdPathField(field: string): string {
  return field.replace(/[.\\[\]{}]/g, (char) => `\\${char}`);
}

function mergeFieldsForValidator(
  validator: GenericValidator | undefined,
  prefix = "",
): MergeField[] {
  if (validator === undefined) return [];
  const meta = fieldMeta.decode(validator);
  if (meta?.placement === "replicated" && prefix) {
    if (meta.merge.kind === "doc") assertEmptyDocument(prefix, meta.merge.projection);
    assertNoStorageId(prefix, meta.merge);
    const optional = validator.isOptional === "optional";
    return [{ field: prefix, ...meta.merge, ...(optional ? { optional: true as const } : {}) }];
  }
  if (validator.kind !== "object") return [];
  return Object.entries(validator.fields).flatMap(([field, child]) =>
    mergeFieldsForValidator(child, prefix ? `${prefix}.${field}` : field),
  );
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
  const [path] = storageIdPathsForValidator(declared, field);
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

function userIndex(
  table: ExportedTable,
  index: ExportedTable["indexes"][number],
): { name: string; fields: string[] } {
  if (index.indexDescriptor === "by_id" || index.indexDescriptor === "by_creation_time") {
    throw new Error(`index name ${table.tableName}.${index.indexDescriptor} is reserved`);
  }
  return {
    name: index.indexDescriptor,
    fields: index.fields.includes("_creationTime")
      ? index.fields
      : [...index.fields, "_creationTime"],
  };
}

/**
 * Index columns store order-preserving keys, so any value type is indexable (including a union
 * like `v.union(v.int64(), v.boolean())`). We only validate that the field exists in the schema.
 */
function assertIndexedFieldExists(table: ExportedTable, field: string): void {
  if (!fieldTypesForSegments(table.documentType, field.split(".")).length) {
    throw new Error(`index field ${table.tableName}.${field} is not present in the table schema`);
  }
}

function rejectUnsupportedIndexes(
  table: ExportedTable,
  placements: EmbeddedSchemaPlacements,
): void {
  const merge = new Set(placements.fields[table.tableName]?.merge ?? []);
  for (const index of table.indexes) {
    for (const field of index.fields)
      assertNoMergeIndexPath(table.tableName, index.indexDescriptor, field, merge);
  }
  const remote = new Set(placements.indexes[table.tableName]?.remote ?? []);
  for (const [kind, indexes] of [
    ["staged database", table.stagedDbIndexes],
    ["search", table.searchIndexes],
    ["staged search", table.stagedSearchIndexes],
    ["vector", table.vectorIndexes],
    ["staged vector", table.stagedVectorIndexes],
  ] as const) {
    const unsupported = indexes.find((index) => !remote.has(index.indexDescriptor));
    if (unsupported) {
      throw new Error(`embedded storage does not support ${kind} indexes on ${table.tableName}`);
    }
  }
}

function assertNoMergeIndexPath(
  table: string,
  index: string,
  field: string,
  merge: ReadonlySet<string>,
): void {
  for (const path of merge) {
    if (field === path || field.startsWith(`${path}.`) || path.startsWith(`${field}.`)) {
      throw new Error(
        `index ${table}.${index} cannot contain collaborative field ${field}; index an explicit derived field instead`,
      );
    }
  }
}

function fieldTypesForSegments(
  validator: ValidatorJSON,
  segments: readonly string[],
): ObjectFieldType[] {
  if (!segments.length) return [];
  if (validator.type === "union") {
    return validator.value.flatMap((member) => fieldTypesForSegments(member, segments));
  }
  if (validator.type !== "object") return [];
  const [segment, ...rest] = segments;
  const field = validator.value[segment!];
  if (!field) return [];
  if (!rest.length) return [field];
  return fieldTypesForSegments(field.fieldType, rest);
}

function storageColumn(field: string, columns: ReadonlyMap<string, { field: string }>): string {
  if (field === "_id") return "id";
  if (field === "_creationTime") return "creation_time_ms";
  for (const [name, column] of columns) {
    if (column.field === field) return name;
  }
  throw new Error(`missing storage column for indexed field ${field}`);
}

function columnName(field: string, existing: ReadonlyMap<string, unknown>): string {
  const preferred = `idx_${sanitize(field)}`;
  let name = preferred.slice(0, 64);
  let suffix = 1;
  while (existing.has(name)) {
    const tail = `_${suffix++}`;
    name = `${preferred.slice(0, 64 - tail.length)}${tail}`;
  }
  return name;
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
