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
  keyedMeta,
  readersMeta,
  scopeMeta,
  sealedMeta,
  type EmbeddedMergeValidator,
} from "./meta";
import {
  decodeValidator,
  tableMark,
  type EmbeddedFields,
  type EmbeddedTablePlacement,
  type EmbeddedTableValidator,
} from "./table";
import type { StoreSchema, TableDef } from "../storage/types";
import type { Rendered } from "../../../../docs/spec/fields/log.yaml";
import type { Schema as Untouched } from "../../../../docs/spec/storage/component/tables.md";
import type { Deployment } from "../../../../docs/spec/mutations/replay.yaml";
import type { Audience, Unindexed } from "../../../../docs/spec/fields/sealed.yaml";
import type { Defined as Vectored } from "../../../../docs/spec/search/vector.yaml";
import type { Scope } from "../../../../docs/spec/mutations/revisions.yaml";
import type {
  Analyzed,
  Defined,
  Derived,
  Empty,
  Marked,
  Models,
  Projected,
  Replicated,
  Stored,
} from "../../../../docs/spec/runtime/schema.yaml";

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
/** {@link Projected} */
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

/** {@link Models} */
export type ServerDataModel<Schema extends EmbeddedSchema> = DataModelFromSchemaDefinition<
  SchemaDefinition<HostedTables<SourceTableTypes<Schema>>, true>
>;
/** {@link Models} */
export type ReplicatedDataModel<Schema extends EmbeddedSchema> = DataModelFromSchemaDefinition<
  SchemaDefinition<ReplicatedTables<SourceTableTypes<Schema>>, true>
>;
/** {@link Models} {@link Deployment} */
export type ReachedDataModel<Schema extends EmbeddedSchema> = DataModelFromSchemaDefinition<
  SchemaDefinition<ReachedTables<SourceTableTypes<Schema>>, true>
>;
/** {@link Models} */
export type DeviceDataModel<Schema extends EmbeddedSchema> = DataModelFromSchemaDefinition<
  SchemaDefinition<DeviceTables<SourceTableTypes<Schema>>, true>
>;

/** {@link Stored} */
export interface EmbeddedIndexPlacements {
  replicated: string[];
  remote: string[];
  local: string[];
}

/** {@link Analyzed} */
export interface EmbeddedSchemaPlacements {
  replicatedTables: string[];
  remoteTables: string[];
  localTables: string[];
  /** {@link Analyzed} */
  merge: Record<string, string[]>;
  /** {@link Analyzed} */
  sealed: Record<string, string[]>;
  /** {@link Analyzed} */
  audiences: Record<string, string>;
  /** {@link Analyzed} {@link Audience} */
  keyed: Record<string, { field: string; keyed: string | number | boolean }>;
  /** {@link Scope} */
  scopes: Record<string, string>;
  indexes: Record<string, EmbeddedIndexPlacements>;
}

/** {@link Derived} */
export type StoreTables = Pick<StoreSchema, "tables">;

/** {@link Analyzed} */
export interface EmbeddedSchemaAnalysis {
  placements: EmbeddedSchemaPlacements;
  storeSchema: StoreTables;
  tables: string[];
}

export type MergeField = NonNullable<StoreSchema["tables"][number]["mergeFields"]>[number];

/** {@link Defined} {@link Projected} */
export class EmbeddedSchema<Tables extends GenericSchema = GenericSchema> {
  /** {@link Defined} */
  readonly source: Tables;
  readonly strictTableNameTypes = true;
  readonly schemaValidation: boolean;

  /** {@link Defined} */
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

  /** {@link Projected}, {@link Untouched} */
  get tables(): HostedTables<Tables> {
    // docs/spec/runtime/schema.yaml, Projected
    return layout(this).hosted as HostedTables<Tables>;
  }

  /** {@link Marked} */
  static decode(value: unknown): EmbeddedSchema | undefined {
    return schemaMark.decode(value);
  }

  // docs/spec/principles.yaml, Convex
  doc<Name extends string>(
    name: Name & keyof HostedTables<Tables>,
  ): DocValidator<Name, HostedTables<Tables>[Name & keyof HostedTables<Tables>]["validator"]> {
    return docValidator(name, hostedTable(this.tables, name));
  }

  id<Name extends string>(name: Name & keyof HostedTables<Tables>): VId<GenericId<Name>> {
    hostedTable(this.tables, name);
    return v.id(name);
  }

  /** {@link Projected} */
  export(): string {
    const hosted = defineSchema(this.tables, { schemaValidation: this.schemaValidation });
    return exportDefinition<string>(hosted);
  }

  /** {@link Analyzed} */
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

/** {@link Derived} */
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
    keyed: {},
    scopes: {},
  };
  const stored: TableDef[] = [];
  ensureAudiences(tables);
  for (const [name, table] of Object.entries(tables)) {
    const placement = tableMark.decode(table) ?? unmarked;
    placements[`${placement}Tables`].push(name);
    const merge = mergeFieldsForValidator(table.validator);
    const exported = exportDefinition<ExportedTableDefinition>(table);
    const indexes: EmbeddedIndexPlacements = { local: [], remote: [], replicated: [] };
    // docs/spec/runtime/schema.yaml, Stored
    for (const index of exportedIndexes(exported)) {
      const remote = !["database", "search", "vector", "staged vector"].includes(index.kind);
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
        const table = sealing === undefined ? undefined : audienceTable(fields, sealing.audience);
        return sealing === undefined || table === undefined
          ? []
          : [
              {
                field,
                audience: sealing.audience,
                table,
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
    const target = audienced === undefined ? undefined : audienceTable(fields, audienced);
    const audience =
      audienced === undefined || target === undefined
        ? undefined
        : { field: audienced, table: target };
    let keyedDef: { field: string; keyed: string | number | boolean } | undefined;
    for (const [field, validator] of Object.entries(fields)) {
      const keyed = keyedMeta.decode(validator);
      if (keyed === undefined) continue;
      keyedDef = { field, keyed: keyed.keyed };
      placements.keyed[name] = keyedDef;
    }
    placements.indexes[name] = indexes;
    const scope = scoped(name, placement, fields);
    if (scope !== undefined) placements.scopes[name] = scope;
    if (placement === "remote") continue;
    const readers = Object.entries(fields).flatMap(([field, validator]) => {
      const meta = readersMeta.decode(validator);
      const table = meta === undefined ? undefined : audienceTable(fields, meta.audience);
      return meta === undefined || table === undefined
        ? []
        : [
            {
              field,
              audience: meta.audience,
              table,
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
      ...(keyedDef === undefined ? {} : { keyed: keyedDef }),
      ...(audience === undefined ? {} : { audience }),
      ...(scope === undefined ? {} : { scope }),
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

/** {@link Audience} {@link Unindexed} */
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
    const keyed = Object.entries(fields).flatMap(([field, validator]) =>
      keyedMeta.decode(validator) === undefined ? [] : [field],
    );
    if (keyed[0] !== undefined && !audiences.has(name))
      throw new EmbeddedDefinitionError(
        `e.keyed field ${name}.${keyed[0]} is in a table no e.readers membership table names its audience`,
      );
    if (keyed.length > 1)
      throw new EmbeddedDefinitionError(
        `audience table ${name} marks two e.keyed fields, ${keyed.join(" and ")}`,
      );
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
    const named = new Set(
      Object.values(fields).flatMap((validator) => {
        const audienced = audienceMeta.decode(validator);
        if (audienced !== undefined) return [];
        return sealedMeta.decode(validator)?.audience ?? [];
      }),
    );
    for (const [field, validator] of Object.entries(fields))
      if (audienceMeta.decode(validator) !== undefined) named.add(field);
    const [audience, other] = [...named].sort(compare);
    if (other !== undefined)
      throw new EmbeddedDefinitionError(
        `table ${name} names two audience fields, ${audience} and ${other}: a table names one, its e.audience field and every sealed field's alike`,
      );
    if (audience !== undefined && audiences.has(name))
      throw new EmbeddedDefinitionError(
        `audience table ${name} names audience field ${audience}: an audience row is its own room's row`,
      );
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

// docs/spec/runtime/schema.yaml, Marked
function layout(schema: EmbeddedSchema): Layout {
  const held = layoutMark.decode(schema);
  if (held === undefined) throw new EmbeddedInvariantError("an embedded schema has no layout");
  return held;
}

/** {@link Defined} {@link Stored} */
export function defineEmbeddedSchema<Tables extends GenericSchema>(
  tables: Tables,
  options?: DefineSchemaOptions<true>,
): EmbeddedSchema<Tables> {
  return new EmbeddedSchema(tables, options);
}

/** {@link Replicated} */
export function ensureReplicatedTable(tables: readonly string[], table: string): void {
  if (!tables.includes(table)) {
    throw hostedError(
      "EMBEDDED_UNSUPPORTED",
      `Replicated functions cannot access non-replicated table ${table}.`,
    );
  }
}

/** {@link Replicated} */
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

/** {@link Stored} {@link Projected} */
function exportedIndexes(exported: ExportedTableDefinition): Array<{
  name: string;
  paths: string[];
  kind: "database" | "staged database" | "search" | "staged search" | "vector" | "staged vector";
  declare: (table: TableDefinition) => TableDefinition;
}> {
  // docs/spec/runtime/schema.yaml, Stored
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

/** {@link Projected} */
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
  // docs/spec/mutations/commit/timestamps.yaml, Staged
  const staged = stagedValidator(table);
  if (staged === undefined) return result;
  if (staged.kind !== "object" && mergeFieldsForValidator(table.validator).length > 0)
    throw new EmbeddedDefinitionError(`${name} must stage an object field map`);
  return result.staged(hostedValidator(staged));
}

/** {@link Projected} */
function hostedValidator(validator: GenericValidator): GenericValidator {
  return validator.kind === "object" ? v.object(serverFields(validator.fields)) : validator;
}

/** {@link Projected} {@link Rendered} */
function serverFields(fields: Record<string, GenericValidator>): Record<string, GenericValidator> {
  return Object.fromEntries(
    Object.entries(fields).map(([fieldName, field]) => {
      const merge = fieldMeta.decode(field)?.merge;
      if (merge === undefined) return [fieldName, field];
      const rendered = merge.kind === "text" ? v.string() : v.any();
      return [
        fieldName,
        v.optional(
          sealedMeta.decode(field) === undefined ? rendered : v.union(v.bytes(), rendered),
        ),
      ];
    }),
  );
}

/** {@link Projected} */
function stagedValidator(table: TableDefinition): GenericValidator | undefined {
  const staged: unknown = Reflect.get(table, "stagedValidator");
  return decodeValidator(staged);
}

/** {@link Scope} */
function scoped(
  name: string,
  placement: string,
  fields: Record<string, GenericValidator>,
): string | undefined {
  const marked = Object.entries(fields).filter(
    ([, validator]) => scopeMeta.decode(validator) !== undefined,
  );
  const [first, second] = marked;
  if (first === undefined) return undefined;
  const [field, validator] = first;
  if (second !== undefined)
    throw new EmbeddedDefinitionError(
      `table ${name} marks two e.scope fields, ${field} and ${second[0]}`,
    );
  if (placement !== "replicated" || validator.kind !== "id" || validator.isOptional !== "required")
    throw new EmbeddedDefinitionError(
      `e.scope field ${name}.${field} must be a required v.id of a replicatedTable`,
    );
  return field;
}

/** {@link Audience} */
function audienceTable(
  fields: Record<string, GenericValidator>,
  field: string,
): string | undefined {
  const audience = fields[field];
  return audience?.kind === "id" ? audience.tableName : undefined;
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
  const scope = scopeMeta.decode(validator);
  if (scope !== undefined) return `scope ${scope.table}`;
  const sealing = sealedMeta.decode(validator);
  if (sealing === undefined) return undefined;
  return `sealed ${sealing.audience} ${JSON.stringify(encodeValidator(sealing.validator))}`;
}

function tryObjectFields(table: TableDefinition): Record<string, GenericValidator> | undefined {
  const { validator } = table;
  return validator.kind === "object" ? validator.fields : undefined;
}

/** {@link Projected} */
function exportDefinition<Shape>(definition: object): Shape {
  const method: unknown = Reflect.get(definition, "export");
  if (typeof method !== "function") throw new EmbeddedDefinitionError("definition has no export()");
  return method.call(definition);
}

/** {@link Stored} */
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
      !["database", "search", "vector", "staged vector"].includes(index.kind) &&
      !remoteIndexes.includes(index.name),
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
      // docs/spec/runtime/schema.yaml, Stored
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
  // docs/spec/search/vector.yaml, Defined
  const vectorIndexes = [
    ...exported.vectorIndexes.map((index) => ({ index, staged: false })),
    ...exported.stagedVectorIndexes.map((index) => ({ index, staged: true })),
  ].map(({ index: { indexDescriptor, vectorField, dimensions, filterFields }, staged }) => {
    if (!Number.isInteger(dimensions) || dimensions < 2 || dimensions > 4096) {
      throw new EmbeddedDefinitionError(`Dimensions ${dimensions} must be between 2 and 4096.`);
    }
    if (filterFields.length > 16) {
      throw new EmbeddedDefinitionError(
        `vector index ${name}.${indexDescriptor} declares ${filterFields.length} filter fields; at most 16`,
      );
    }
    for (const field of [vectorField, ...filterFields]) {
      if (merge.has(root(field))) {
        throw new EmbeddedDefinitionError(
          `index ${name}.${indexDescriptor} cannot contain collaborative field ${field}`,
        );
      }
    }
    if (!overlapsArrayFloat64(document, vectorField.split("."))) {
      throw new EmbeddedDefinitionError(
        `vector index ${name}.${indexDescriptor} reads ${vectorField}, which holds no array of float64`,
      );
    }
    return { name: indexDescriptor, field: vectorField, dimensions, filters: filterFields, staged };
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
    ...(vectorIndexes.length === 0 ? {} : { vectorIndexes }),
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

/** {@link Stored} */
/** {@link Vectored} */
function overlapsArrayFloat64(validator: ValidatorJSON, segments: readonly string[]): boolean {
  const [segment, ...rest] = segments;
  if (validator.type === "any") return true;
  if (validator.type === "union") {
    return validator.value.some((member) => overlapsArrayFloat64(member, segments));
  }
  if (segment === undefined) {
    return (
      validator.type === "array" &&
      (validator.value.type === "number" || validator.value.type === "any")
    );
  }
  if (validator.type !== "object") return false;
  const field = validator.value[segment];
  return field === undefined || overlapsArrayFloat64(field.fieldType, rest);
}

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

/** {@link Empty} */
function ensureEmptyObject(field: string, validator: ValidatorJSON): void {
  const missing = requiredPath(validator, field);
  if (missing !== undefined) {
    throw new EmbeddedDefinitionError(
      `Collaborative object field ${field} declares fields an empty object does not satisfy: ${missing} is required but absent`,
    );
  }
}

/** {@link Empty} */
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
