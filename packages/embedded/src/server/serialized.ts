import { EmbeddedDefinitionError } from "../lib/error";
import {
  decodeMerged,
  decodePlaced,
  decodePlacements,
  decodeTable,
  type SerializedAnalysis,
} from "../schema/analysis";
import type { EmbeddedSchemaPlacements } from "../schema/define";
import type { TableDef } from "../storage/types";
import type { Analyzed, Placed } from "./installation";
import type { Analysis } from "../../../../docs/engineering/size.yaml";

/**
 * {@link Analysis}: a schema's analysis as the bundler generates it, the placements and each
 * store table as JSON text apart, each parsed and decoded at its first read: a nested call that
 * writes one table parses the placements and that table alone, and decodes of the placements the
 * tables they place unless it queries an index.
 */
export class Serialized implements Analyzed {
  #parsed: unknown;
  #placed: Placed | undefined;
  #placements: EmbeddedSchemaPlacements | undefined;
  readonly #tables = new Map<string, TableDef>();
  readonly #merged = new Map<string, Pick<TableDef, "mergeFields">>();
  readonly #json = new Map<string, unknown>();

  constructor(private readonly analysis: SerializedAnalysis) {}

  get placed(): Placed {
    this.#placed ??= this.#placements ?? decodePlaced(this.#placing) ?? Serialized.#unread();
    return this.#placed;
  }

  get placements(): EmbeddedSchemaPlacements {
    this.#placements ??= decodePlacements(this.#placing) ?? Serialized.#unread();
    return this.#placements;
  }

  get #placing(): unknown {
    this.#parsed ??= JSON.parse(this.analysis.placements);
    return this.#parsed;
  }

  get names(): readonly string[] {
    return Object.keys(this.analysis.tables);
  }

  table(name: string): TableDef | undefined {
    const held = this.#tables.get(name);
    if (held !== undefined) return held;
    const json = this.#parse(name);
    if (json === undefined) return undefined;
    const table = decodeTable(json) ?? Serialized.#unread();
    this.#tables.set(name, table);
    return table;
  }

  merged(name: string): Pick<TableDef, "mergeFields"> | undefined {
    const held = this.#tables.get(name) ?? this.#merged.get(name);
    if (held !== undefined) return held;
    const json = this.#parse(name);
    if (json === undefined) return undefined;
    const merged = decodeMerged(json) ?? Serialized.#unread();
    this.#merged.set(name, merged);
    return merged;
  }

  /** Table `name`'s JSON, parsed once however many of its parts are decoded. */
  #parse(name: string): unknown {
    const held = this.#json.get(name);
    if (held !== undefined) return held;
    const raw = Object.hasOwn(this.analysis.tables, name) ? this.analysis.tables[name] : undefined;
    if (raw === undefined) return undefined;
    const json: unknown = JSON.parse(raw);
    this.#json.set(name, json);
    return json;
  }

  static #unread(this: void): never {
    throw new EmbeddedDefinitionError(
      "_embedded/schema.ts holds no schema analysis this package reads: regenerate it.",
    );
  }
}
