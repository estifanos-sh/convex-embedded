import type { EmbeddedSchema, EmbeddedSchemaPlacements } from "../schema/define";
import type { DefineEmbeddedOptions, EmbeddedComponent, MergeFields } from "./define";
import type { FunctionManifest } from "./query";
import { Walk } from "../schema/id";
import type { Kind } from "../sequence/schema";
import { Kinds } from "./kinds";

/**
 * What one embedded application's server functions read about it: its component, the bundler's
 * manifest, and what its schema places where. The app's `Embedded` holds it privately and hands
 * it to the builders and transport endpoints it constructs.
 */
export class Installation {
  readonly component: EmbeddedComponent;
  readonly manifest: FunctionManifest | undefined;
  readonly tableNames: string[];
  /** The collaborative fields of each replicated table, by name. */
  readonly mergeFields: MergeFields;
  /** Each collaborative field's kind as the sequenced engine reads it, by table and name. */
  readonly kinds: ReadonlyMap<string, ReadonlyMap<string, Kind>>;
  readonly placements: EmbeddedSchemaPlacements;
  /** Each replicated table's indexes, by name, with the fields each orders by. */
  readonly indexes: ReadonlyMap<string, ReadonlyMap<string, string[]>>;
  /** Where each replicated table's values hold ids, compiled once from its document validator. */
  readonly walks: ReadonlyMap<string, Walk>;
  /**
   * The collaborative texts a search index names, by table: the only collaborative fields whose
   * rendered value the app row keeps, as the string Convex's index reads.
   */
  readonly searched: ReadonlyMap<string, ReadonlySet<string>>;

  constructor({ component, manifest, schema }: DefineEmbeddedOptions<EmbeddedSchema>) {
    this.component = component;
    this.manifest = manifest;
    const { placements, storeSchema } = schema.analysis;
    this.placements = placements;
    this.tableNames = placements.replicatedTables;
    this.indexes = new Map(
      storeSchema.tables.map((table) => [
        table.name,
        new Map(table.indexes.map((index) => [index.name, index.fields])),
      ]),
    );
    this.mergeFields = new Map(
      storeSchema.tables.flatMap((table) =>
        table.mergeFields === undefined
          ? []
          : [[table.name, new Map(table.mergeFields.map((field) => [field.field, field]))]],
      ),
    );
    this.kinds = new Map(
      [...this.mergeFields].map(([table, fields]) => [
        table,
        new Map([...fields].map(([field, definition]) => [field, Kinds.of(definition)])),
      ]),
    );
    this.walks = new Map(
      storeSchema.tables.map((table) => [table.name, Walk.compile(table.document)]),
    );
    this.searched = new Map(
      storeSchema.tables.map((table) => {
        const merge = new Set(table.mergeFields?.map(({ field }) => field));
        return [
          table.name,
          new Set(
            (table.searchIndexes ?? []).flatMap(({ fields: [field] }) =>
              field !== undefined && merge.has(field) ? [field] : [],
            ),
          ),
        ];
      }),
    );
  }
}
