import type { EmbeddedSchema, EmbeddedSchemaPlacements } from "../schema/define";
import type { DefineEmbeddedOptions, EmbeddedComponent, MergeFields } from "./define";
import type { FunctionManifest } from "./query";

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
  readonly placements: EmbeddedSchemaPlacements;
  /** Each replicated table's indexes, by name, with the fields each orders by. */
  readonly indexes: ReadonlyMap<string, ReadonlyMap<string, string[]>>;
  /** The collaborative texts of each table that a search index searches, mirrored in the row. */
  readonly mirrored: ReadonlyMap<string, ReadonlySet<string>>;
  /** Each replicated table's document validator, which says where its values hold ids. */
  readonly documents: ReadonlyMap<string, unknown>;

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
    this.documents = new Map(storeSchema.tables.map((table) => [table.name, table.document]));
    this.mirrored = new Map(
      storeSchema.tables.map((table) => [
        table.name,
        new Set(
          (table.searchIndexes ?? []).flatMap(({ fields: [field] }) =>
            field !== undefined && this.mergeFields.get(table.name)?.get(field)?.kind === "text"
              ? [field]
              : [],
          ),
        ),
      ]),
    );
  }
}
