import { EmbeddedDefinitionError } from "../lib/error";
import { record, text } from "../lib/record";
import { decodePlacements, decodeTable } from "../schema/analysis";
import type { EmbeddedSchemaPlacements } from "../schema/define";
import type { TableDef } from "../storage/types";
import type { Analyzed } from "./installation";
import type { Analysis } from "../../../../docs/engineering/size.yaml";

interface Parsed {
  readonly placements: unknown;
  readonly tables: ReadonlyMap<string, unknown>;
}

/**
 * {@link Analysis}: a schema's analysis as the bundler generates it, the JSON its own build wrote,
 * parsed at the first read, so a context that reads none parses none, and each part decoded at its
 * first read: a nested call that writes one table decodes the placements and that table alone.
 */
export class Serialized implements Analyzed {
  #parsed: Parsed | undefined;
  #placements: EmbeddedSchemaPlacements | undefined;
  readonly #tables = new Map<string, TableDef>();

  constructor(private readonly text: string) {}

  get placements(): EmbeddedSchemaPlacements {
    this.#placements ??= decodePlacements(this.#raw.placements) ?? Serialized.#unread();
    return this.#placements;
  }

  get names(): readonly string[] {
    return [...this.#raw.tables.keys()];
  }

  table(name: string): TableDef | undefined {
    const held = this.#tables.get(name);
    if (held !== undefined) return held;
    const raw = this.#raw.tables.get(name);
    if (raw === undefined) return undefined;
    const table = decodeTable(raw) ?? Serialized.#unread();
    this.#tables.set(name, table);
    return table;
  }

  get #raw(): Parsed {
    if (this.#parsed !== undefined) return this.#parsed;
    const analysis = record(JSON.parse(this.text));
    const tables: unknown = record(analysis?.storeSchema)?.tables;
    if (analysis === undefined || !Array.isArray(tables)) return Serialized.#unread();
    const named = new Map<string, unknown>();
    for (const table of tables) {
      const name = text(record(table)?.name);
      if (name === undefined) return Serialized.#unread();
      named.set(name, table);
    }
    this.#parsed = { placements: analysis.placements, tables: named };
    return this.#parsed;
  }

  static #unread(this: void): never {
    throw new EmbeddedDefinitionError(
      "_embedded/schema.ts holds no schema analysis this package reads: regenerate it.",
    );
  }
}
