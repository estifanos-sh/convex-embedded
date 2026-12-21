import { Loads } from "../component/loads";
import type { EmbeddedSchemaPlacements, StoreTables } from "../schema/define";
import type { SealedFieldDef, TableDef } from "../storage/types";
import type { EmbeddedComponent, MergeFields } from "./define";
import { Lookup } from "./lookup";
import type { Queries } from "./queries";
import type { Placements } from "./query";
import { Walk } from "../schema/id";
import type { Kind } from "../sequence/schema";
import { Kinds } from "./kinds";
import { Embedded } from "../schema/embedded";
import type { Filed, Inline } from "../../../../docs/spec/fields/lineage.yaml";
import type { Projected } from "../../../../docs/spec/sync/peers.yaml";
import type { Scope } from "../../../../docs/spec/mutations/revisions.yaml";

type Readers = NonNullable<StoreTables["tables"][number]["readers"]>;

export type Placed = Pick<EmbeddedSchemaPlacements, "replicatedTables" | "remoteTables">;

export interface Analyzed {
  readonly placements: EmbeddedSchemaPlacements;
  readonly placed: Placed;
  readonly names: readonly string[];
  table(name: string): TableDef | undefined;
  merged(name: string): Pick<TableDef, "mergeFields"> | undefined;
}

class Derived {
  readonly indexes: ReadonlyMap<string, ReadonlyMap<string, string[]>>;
  readonly mergeFields: MergeFields;
  readonly memberships: ReadonlyMap<string, Readers>;
  readonly sealed: ReadonlyMap<string, readonly SealedFieldDef[]>;
  readonly kinds: ReadonlyMap<string, ReadonlyMap<string, Kind>>;
  readonly walks: ReadonlyMap<string, Walk>;
  #named: ReadonlySet<string> | undefined;
  #audienced: ReadonlySet<string> | undefined;

  constructor(private readonly schema: Analyzed) {
    const names = () => schema.names;
    this.indexes = new Lookup(names, (name) => {
      const table = schema.table(name);
      return table === undefined
        ? undefined
        : new Map(table.indexes.map((index) => [index.name, index.fields]));
    });
    const mergeFields = new Lookup(names, (name) => {
      const fields = schema.merged(name)?.mergeFields;
      return fields === undefined
        ? undefined
        : new Map(fields.map((field) => [field.field, field]));
    });
    this.mergeFields = mergeFields;
    this.memberships = new Lookup(names, (name) => schema.table(name)?.readers);
    this.sealed = new Lookup(names, (name) => schema.table(name)?.sealedFields);
    const kinds = new Lookup(names, (name) => {
      const fields = mergeFields.get(name);
      return fields === undefined
        ? undefined
        : new Map([...fields].map(([field, definition]) => [field, Kinds.encode(definition)]));
    });
    this.kinds = kinds;
    this.walks = new Lookup(names, (name) => {
      const table = schema.table(name);
      return table === undefined
        ? undefined
        : Walk.compile(table.document, { kind: "map", fields: [...(kinds.get(name) ?? [])] });
    });
  }

  get placements(): EmbeddedSchemaPlacements {
    return this.schema.placements;
  }

  /** {@link Filed} */
  get named(): ReadonlySet<string> {
    if (this.#named !== undefined) return this.#named;
    const named = new Set<string>();
    for (const table of this.tableNames) {
      const fields = this.mergeFields.get(table);
      if (fields === undefined) continue;
      const walk = this.walks.get(table);
      for (const field of fields.keys())
        for (const owner of walk?.tables(field) ?? []) named.add(owner);
    }
    this.#named = named;
    return named;
  }

  /** {@link Projected} */
  get audienced(): ReadonlySet<string> {
    if (this.#audienced !== undefined) return this.#audienced;
    const audienced = new Set<string>();
    for (const table of this.tableNames) {
      const readers = this.memberships.get(table);
      if (readers !== undefined) audienced.add(readers.table);
    }
    this.#audienced = audienced;
    return audienced;
  }

  get tableNames(): string[] {
    return this.schema.placed.replicatedTables;
  }

  get remoteTables(): string[] {
    return this.schema.placed.remoteTables;
  }
}

export class Installation {
  readonly component: EmbeddedComponent;
  readonly manifest: Placements | undefined;
  readonly loads: Loads;
  /** docs/spec/sync/pages.yaml, Reduced */
  readonly queries: Queries | undefined;
  readonly #schema: Analyzed;
  #derived: Derived | undefined;

  constructor({
    component,
    manifest,
    schema,
    contexts,
    queries,
  }: {
    component: EmbeddedComponent;
    manifest?: Placements | undefined;
    schema: Analyzed;
    contexts?: Readonly<Record<string, number>> | undefined;
    queries?: Queries | undefined;
  }) {
    this.component = component;
    this.manifest = manifest;
    this.loads = contexts === undefined ? Loads.NONE : new Loads(contexts);
    this.queries = queries;
    this.#schema = schema;
  }

  private get derived(): Derived {
    this.#derived ??= new Derived(this.#schema);
    return this.#derived;
  }

  get tableNames(): string[] {
    return this.derived.tableNames;
  }

  get remoteTables(): string[] {
    return this.derived.remoteTables;
  }

  get mergeFields(): MergeFields {
    return this.derived.mergeFields;
  }

  get memberships(): ReadonlyMap<string, Readers> {
    return this.derived.memberships;
  }

  get audiences(): Readonly<Record<string, string>> {
    return this.derived.placements.audiences;
  }

  /** {@link Scope} */
  get scopes(): Readonly<Record<string, string>> {
    return this.derived.placements.scopes;
  }

  /** {@link Projected} */
  get audienced(): ReadonlySet<string> {
    return this.derived.audienced;
  }

  /** {@link Projected} */
  roomed(table: string): boolean {
    return this.audiences[table] !== undefined || this.derived.audienced.has(table);
  }

  /** {@link Projected}, {@link Inline} */
  room(table: string, rowId: string, row: Record<string, unknown> | undefined): unknown {
    const { lineage, refs } = Embedded.decode(row);
    const field = this.audiences[table];
    if (field !== undefined) return refs[`/${field}`] ?? row?.[field];
    return this.derived.audienced.has(table) ? (lineage ?? rowId) : undefined;
  }

  get sealed(): ReadonlyMap<string, readonly SealedFieldDef[]> {
    return this.derived.sealed;
  }

  get kinds(): ReadonlyMap<string, ReadonlyMap<string, Kind>> {
    return this.derived.kinds;
  }

  get placements(): EmbeddedSchemaPlacements {
    return this.derived.placements;
  }

  get indexes(): ReadonlyMap<string, ReadonlyMap<string, string[]>> {
    return this.derived.indexes;
  }

  get walks(): ReadonlyMap<string, Walk> {
    return this.derived.walks;
  }

  /** {@link Filed} */
  get named(): ReadonlySet<string> {
    return this.derived.named;
  }
}
