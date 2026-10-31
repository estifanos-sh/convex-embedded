import type {
  EmbeddedSchema,
  EmbeddedSchemaAnalysis,
  EmbeddedSchemaPlacements,
  StoreTables,
} from "../schema/define";
import type { DefineEmbeddedOptions, EmbeddedComponent, MergeFields } from "./define";
import type { Placements } from "./query";
import type { IdFields } from "../component/sequenced/lineage";
import { Walk } from "../schema/id";
import type { Kind } from "../sequence/schema";
import { Kinds } from "./kinds";
import { SearchCopy } from "./search";

/**
 * What an installation derives from its schema, each part built the first time a function reads
 * it, so a call pays for the parts its run reads.
 */
class Derived {
  #mergeFields: MergeFields | undefined;
  #kinds: ReadonlyMap<string, ReadonlyMap<string, Kind>> | undefined;
  #indexes: ReadonlyMap<string, ReadonlyMap<string, string[]>> | undefined;
  #walks: ReadonlyMap<string, Walk> | undefined;
  #idFields: IdFields | undefined;
  #searched: ReadonlyMap<string, ReadonlySet<string>> | undefined;
  #filters: ReadonlyMap<string, ReadonlySet<string>> | undefined;
  #versioned: ReadonlyMap<string, ReadonlyMap<string, string>> | undefined;
  #analysis: EmbeddedSchemaAnalysis | undefined;

  constructor(private readonly schema: EmbeddedSchema) {}

  private get analysis(): EmbeddedSchemaAnalysis {
    this.#analysis ??= this.schema.analysis;
    return this.#analysis;
  }

  get placements(): EmbeddedSchemaPlacements {
    return this.analysis.placements;
  }

  get tableNames(): string[] {
    return this.placements.replicatedTables;
  }

  private get store(): StoreTables {
    return this.analysis.storeSchema;
  }

  get indexes(): ReadonlyMap<string, ReadonlyMap<string, string[]>> {
    this.#indexes ??= new Map(
      this.store.tables.map((table) => [
        table.name,
        new Map(table.indexes.map((index) => [index.name, index.fields])),
      ]),
    );
    return this.#indexes;
  }

  get mergeFields(): MergeFields {
    this.#mergeFields ??= new Map(
      this.store.tables.flatMap((table) =>
        table.mergeFields === undefined
          ? []
          : [[table.name, new Map(table.mergeFields.map((field) => [field.field, field]))]],
      ),
    );
    return this.#mergeFields;
  }

  get kinds(): ReadonlyMap<string, ReadonlyMap<string, Kind>> {
    this.#kinds ??= new Map(
      [...this.mergeFields].map(([table, fields]) => [
        table,
        new Map([...fields].map(([field, definition]) => [field, Kinds.of(definition)])),
      ]),
    );
    return this.#kinds;
  }

  get walks(): ReadonlyMap<string, Walk> {
    this.#walks ??= new Map(
      this.store.tables.map((table) => [table.name, Walk.compile(table.document)]),
    );
    return this.#walks;
  }

  get idFields(): IdFields {
    this.#idFields ??= [...this.mergeFields].flatMap(([table, fields]) => {
      const walk = this.walks.get(table);
      return [...fields.keys()]
        .filter((field) => walk?.declares(field))
        .map((field) => ({ table, field, tables: [...(walk?.tables(field) ?? [])].sort() }));
    });
    return this.#idFields;
  }

  get searched(): ReadonlyMap<string, ReadonlySet<string>> {
    this.#searched ??= SearchCopy.searched(this.store);
    return this.#searched;
  }

  get filters(): ReadonlyMap<string, ReadonlySet<string>> {
    this.#filters ??= SearchCopy.filters(this.store);
    return this.#filters;
  }

  get versioned(): ReadonlyMap<string, ReadonlyMap<string, string>> {
    this.#versioned ??= SearchCopy.indexes(this.store);
    return this.#versioned;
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
  readonly #schema: EmbeddedSchema;
  #derived: Derived | undefined;
  /** Where its searched texts' versions go, with the handles it makes once a module context. */
  readonly search: SearchCopy = new SearchCopy(this);

  constructor({
    component,
    manifest,
    schema,
  }: Omit<DefineEmbeddedOptions<EmbeddedSchema>, "manifest"> & {
    manifest?: Placements | undefined;
  }) {
    this.component = component;
    this.manifest = manifest;
    this.#schema = schema;
  }

  private get derived(): Derived {
    this.#derived ??= new Derived(this.#schema);
    return this.#derived;
  }

  get tableNames(): string[] {
    return this.derived.tableNames;
  }

  /** The collaborative fields of each replicated table, by name. */
  get mergeFields(): MergeFields {
    return this.derived.mergeFields;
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

  /** The collaborative fields whose validator types `v.id` anywhere in them. */
  get idFields(): IdFields {
    return this.derived.idFields;
  }

  /**
   * The collaborative texts a search index names, by table: the only collaborative fields whose
   * rendered value the app row keeps, as the string Convex's index reads.
   */
  get searched(): ReadonlyMap<string, ReadonlySet<string>> {
    return this.derived.searched;
  }

  /** The top-level fields a search index naming a collaborative text filters on, by table. */
  get filters(): ReadonlyMap<string, ReadonlySet<string>> {
    return this.derived.filters;
  }

  /** The search indexes naming a collaborative text, by table, each with the text it names. */
  get versioned(): ReadonlyMap<string, ReadonlyMap<string, string>> {
    return this.derived.versioned;
  }
}
