import type {
  EmbeddedSchema,
  EmbeddedSchemaAnalysis,
  EmbeddedSchemaPlacements,
} from "../schema/define";
import type { TableDef } from "../storage/types";
import type { Analyzed, Placed } from "./installation";

/** A schema's analysis as the schema itself computes it, at the first read, its tables by name. */
export class Computed implements Analyzed {
  #analysis: EmbeddedSchemaAnalysis | undefined;
  #tables: ReadonlyMap<string, TableDef> | undefined;

  constructor(private readonly schema: Pick<EmbeddedSchema, "analysis">) {}

  get placements(): EmbeddedSchemaPlacements {
    return this.#computed.placements;
  }

  get placed(): Placed {
    return this.placements;
  }

  get names(): readonly string[] {
    return [...this.#named.keys()];
  }

  table(name: string): TableDef | undefined {
    return this.#named.get(name);
  }

  merged(name: string): Pick<TableDef, "mergeFields"> | undefined {
    return this.table(name);
  }

  get #computed(): EmbeddedSchemaAnalysis {
    this.#analysis ??= this.schema.analysis;
    return this.#analysis;
  }

  get #named(): ReadonlyMap<string, TableDef> {
    this.#tables ??= new Map(this.#computed.storeSchema.tables.map((table) => [table.name, table]));
    return this.#tables;
  }
}
