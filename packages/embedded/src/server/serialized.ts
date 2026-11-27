import { EmbeddedDefinitionError } from "../lib/error";
import { decodePlacements, decodeTable, type SerializedAnalysis } from "../schema/analysis";
import type { EmbeddedSchemaPlacements } from "../schema/define";
import type { TableDef } from "../storage/types";
import type { Analyzed } from "./installation";
import type { Analysis } from "../../../../docs/engineering/size.yaml";

/**
 * {@link Analysis}: a schema's analysis as the bundler generates it, the placements and each
 * store table as JSON text apart, each parsed and decoded at its first read: a nested call that
 * writes one table parses the placements and that table alone.
 */
export class Serialized implements Analyzed {
  #placements: EmbeddedSchemaPlacements | undefined;
  readonly #tables = new Map<string, TableDef>();

  constructor(private readonly analysis: SerializedAnalysis) {}

  get placements(): EmbeddedSchemaPlacements {
    this.#placements ??=
      decodePlacements(JSON.parse(this.analysis.placements)) ?? Serialized.#unread();
    return this.#placements;
  }

  get names(): readonly string[] {
    return Object.keys(this.analysis.tables);
  }

  table(name: string): TableDef | undefined {
    const held = this.#tables.get(name);
    if (held !== undefined) return held;
    const raw = Object.hasOwn(this.analysis.tables, name) ? this.analysis.tables[name] : undefined;
    if (raw === undefined) return undefined;
    const table = decodeTable(JSON.parse(raw)) ?? Serialized.#unread();
    this.#tables.set(name, table);
    return table;
  }

  static #unread(this: void): never {
    throw new EmbeddedDefinitionError(
      "_embedded/schema.ts holds no schema analysis this package reads: regenerate it.",
    );
  }
}
