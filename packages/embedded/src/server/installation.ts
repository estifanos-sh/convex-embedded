import type {
  EmbeddedSchema,
  EmbeddedSchemaAnalysis,
  EmbeddedSchemaPlacements,
  StoreTables,
} from "../schema/define";
import type { EmbeddedComponent, MergeFields } from "./define";
import type { Placements } from "./query";
import { Walk } from "../schema/id";
import type { Kind } from "../sequence/schema";
import { Kinds } from "./kinds";
import { decodeRelays } from "../schema/stamp";
import type { Members } from "../../../../docs/spec/sync/peers.yaml";

/** A membership table's `e.readers` field, as the store schema declares it. */
type Readers = NonNullable<StoreTables["tables"][number]["readers"]>;

type Analyzed = Pick<EmbeddedSchema, "analysis">;

/**
 * What an installation derives from its schema, each part built the first time a function reads
 * it, so a call pays for the parts its run reads.
 */
class Derived {
  #mergeFields: MergeFields | undefined;
  #kinds: ReadonlyMap<string, ReadonlyMap<string, Kind>> | undefined;
  #indexes: ReadonlyMap<string, ReadonlyMap<string, string[]>> | undefined;
  #walks: ReadonlyMap<string, Walk> | undefined;
  #analysis: EmbeddedSchemaAnalysis | undefined;
  #memberships: ReadonlyMap<string, Readers> | undefined;

  constructor(private readonly schema: Analyzed) {}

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

  get memberships(): ReadonlyMap<string, Readers> {
    this.#memberships ??= new Map(
      this.store.tables.flatMap((table) =>
        table.readers === undefined ? [] : [[table.name, table.readers]],
      ),
    );
    return this.#memberships;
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
      this.store.tables.map((table) => [
        table.name,
        Walk.compile(table.document, {
          kind: "map",
          fields: [...(this.kinds.get(table.name) ?? [])],
        }),
      ]),
    );
    return this.#walks;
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
  readonly #schema: Analyzed;
  #derived: Derived | undefined;

  constructor({
    component,
    manifest,
    schema,
  }: {
    component: EmbeddedComponent;
    manifest?: Placements | undefined;
    schema: Analyzed;
  }) {
    this.component = component;
    this.manifest = manifest;
    this.#schema = schema;
  }

  /** The relay URLs the bundler stamped the manifest with ({@link Members}). */
  get relays(): readonly string[] {
    return decodeRelays(this.manifest);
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

  /** The membership tables, each by its one `e.readers` field. */
  get memberships(): ReadonlyMap<string, Readers> {
    return this.derived.memberships;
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
}
