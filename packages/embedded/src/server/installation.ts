import { Loads } from "../component/loads";
import type { EmbeddedSchemaPlacements, StoreTables } from "../schema/define";
import type { SealedFieldDef, TableDef } from "../storage/types";
import type { EmbeddedComponent, MergeFields } from "./define";
import { Lookup } from "./lookup";
import type { Placements } from "./query";
import { Walk } from "../schema/id";
import type { Kind } from "../sequence/schema";
import { Kinds } from "./kinds";
import type { Filed } from "../../../../docs/spec/fields/lineage.yaml";
import type { Projected } from "../../../../docs/spec/sync/peers.yaml";

/** A membership table's `e.readers` field, as the store schema declares it. */
type Readers = NonNullable<StoreTables["tables"][number]["readers"]>;

/** The tables a schema places replicated and remote, which every call of a replicated function reads. */
export type Placed = Pick<EmbeddedSchemaPlacements, "replicatedTables" | "remoteTables">;

/** What an installation reads of its schema's analysis: the placements, and each store table by name. */
export interface Analyzed {
  readonly placements: EmbeddedSchemaPlacements;
  /** The placements' tables alone, read without the rest of them. */
  readonly placed: Placed;
  /** Every store table's name. */
  readonly names: readonly string[];
  table(name: string): TableDef | undefined;
  /** A store table's collaborative fields, read without the rest of it. */
  merged(name: string): Pick<TableDef, "mergeFields"> | undefined;
}

/**
 * What an installation derives from its schema, each part of a table built the first time a
 * function reads it, so a call pays for the tables its run reads.
 */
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
        : new Map([...fields].map(([field, definition]) => [field, Kinds.of(definition)]));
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

  /** {@link Projected}: the tables some membership table's `e.readers` field names as its
   * audience, each of whose rows is its own room. */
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

/**
 * What one embedded application's server functions read about it: its component, the bundler's
 * manifest, and what its schema places where. The app's `Embedded` holds it privately and hands
 * it to the builders and transport endpoints it constructs. What it derives from the schema is
 * built at its first read, so a device, whose functions read their schema from the pack, never
 * builds it while its modules evaluate.
 */
export class Installation {
  readonly component: EmbeddedComponent;
  readonly manifest: Placements | undefined;
  /** What each nested call holds back as it starts, by the module it reaches. */
  readonly loads: Loads;
  readonly #schema: Analyzed;
  #derived: Derived | undefined;

  /** `contexts`: the index ranges each module's reused context adds to a call, as the generated
   * `_embedded/` carries the build's counts, by the module a reference names. */
  constructor({
    component,
    manifest,
    schema,
    contexts,
  }: {
    component: EmbeddedComponent;
    manifest?: Placements | undefined;
    schema: Analyzed;
    contexts?: Readonly<Record<string, number>> | undefined;
  }) {
    this.component = component;
    this.manifest = manifest;
    this.loads = contexts === undefined ? Loads.NONE : new Loads(contexts);
    this.#schema = schema;
  }

  private get derived(): Derived {
    this.#derived ??= new Derived(this.#schema);
    return this.#derived;
  }

  get tableNames(): string[] {
    return this.derived.tableNames;
  }

  /** The tables only the deployment holds. */
  get remoteTables(): string[] {
    return this.derived.remoteTables;
  }

  /** The collaborative fields of each replicated table, by name. */
  get mergeFields(): MergeFields {
    return this.derived.mergeFields;
  }

  /** The membership tables, each by its one `e.readers` field. */
  get memberships(): ReadonlyMap<string, Readers> {
    return this.derived.memberships;
  }

  /** The field naming each room table's audience row, by table. */
  get audiences(): Readonly<Record<string, string>> {
    return this.derived.placements.audiences;
  }

  /** {@link Projected} */
  get audienced(): ReadonlySet<string> {
    return this.derived.audienced;
  }

  /** {@link Projected}: whether `table`'s rows are in rooms: a table naming an audience, or an
   * audience table, whose rows are their own rooms. */
  roomed(table: string): boolean {
    return this.audiences[table] !== undefined || this.derived.audienced.has(table);
  }

  /** {@link Projected}: the room the row `rowId` of `table`, holding `row`, is in, by its audience
   * row's id: its audience field's value, or its own id for an audience table's row; `undefined`
   * for a row of no room. */
  room(table: string, rowId: string, row: Record<string, unknown> | undefined): unknown {
    const field = this.audiences[table];
    if (field !== undefined) return row?.[field];
    return this.derived.audienced.has(table) ? rowId : undefined;
  }

  /** The sealed fields of each table that declares one, each with its audience field. */
  get sealed(): ReadonlyMap<string, readonly SealedFieldDef[]> {
    return this.derived.sealed;
  }

  /** Each collaborative field's kind as the sequenced engine reads it, by table and name. */
  get kinds(): ReadonlyMap<string, ReadonlyMap<string, Kind>> {
    return this.derived.kinds;
  }

  get placements(): EmbeddedSchemaPlacements {
    return this.derived.placements;
  }

  /** Each replicated table's indexes, by name, with the fields each orders by. */
  get indexes(): ReadonlyMap<string, ReadonlyMap<string, string[]>> {
    return this.derived.indexes;
  }

  /** Where each replicated table's values hold ids, compiled once from its document validator. */
  get walks(): ReadonlyMap<string, Walk> {
    return this.derived.walks;
  }

  /**
   * The tables a collaborative field of a replicated table types an id of, whose rows a replay
   * inserts keep the lineage their replica minted them under ({@link Filed}).
   */
  get named(): ReadonlySet<string> {
    return this.derived.named;
  }
}
