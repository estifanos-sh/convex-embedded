import { type Infer, v, type Value } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import type { Doc, MutationCtx, QueryCtx } from "../server";
import { Spans } from "./spans";

/** The row a field belongs to and the field's name in it: where its rendered value is filed. */
export const placeValidator = v.object({ table: v.string(), rowId: v.string(), field: v.string() });
export type Place = Infer<typeof placeValidator>;

type Part = Extract<Doc<"rendered">, { ref: string }>;

/** One field as its rendered documents hold it: its `fieldRef`, its head's seq and its value. */
export interface Shown {
  readonly ref: string;
  readonly seq: number;
  readonly value: Value;
}

/** A field's rendered documents, and what they hold, as a batch rewrites them. */
export interface Held extends Shown {
  readonly parts: readonly Part[];
}

const missing = () => new EmbeddedInvariantError("sequencer: a field's rendered value");

/**
 * Each replicated row's collaborative fields as a hosted read renders them (AGENTS.md "App tables
 * and the component"): a field's head seq and value, written beside the head by the transaction
 * that starts the field and by every sequencer batch that moves it, and, for a row a replica
 * inserted, the lineage id it minted. A row's documents are one index range, so a hosted read of
 * a row is one range whatever its fields; no push reads them. A string is held in parts a
 * document holds, as the text copy's bases are; any other value is one part.
 */
type Db = QueryCtx["db"];
type Writer = MutationCtx["db"];

export class Rendered<D extends Db = Db> {
  constructor(private readonly db: D) {}

  /** A row's lineage id, when a replica minted it, and each of its fields that has started. */
  async row(
    table: string,
    rowId: string,
  ): Promise<{ lineage: string | undefined; fields: Map<string, Shown> }> {
    let lineage: string | undefined;
    const fields = new Map<string, Part[]>();
    for (const doc of await this.db
      .query("rendered")
      .withIndex("by_table_and_rowid_and_field_and_part", (q) =>
        q.eq("table", table).eq("rowId", rowId),
      )
      .collect()) {
      if (!("ref" in doc)) lineage = doc.lineage;
      else fields.set(doc.field, [...(fields.get(doc.field) ?? []), doc]);
    }
    return {
      lineage,
      fields: new Map([...fields].map(([field, parts]) => [field, Rendered.#joined(parts)])),
    };
  }

  /** The rendered documents of the field `ref` names, which its start wrote. */
  async field(ref: string): Promise<Held> {
    const parts = (
      await this.db
        .query("rendered")
        .withIndex("by_ref_and_part", (q) => q.eq("ref", ref))
        .collect()
    ).filter((part): part is Part => "ref" in part);
    return { ...Rendered.#joined(parts), parts };
  }

  /** File a row a replica inserted under the lineage id it minted. */
  async mint(this: Rendered<Writer>, table: string, rowId: string, lineage: string) {
    await this.db.insert("rendered", { table, rowId, lineage });
  }

  /** Start the field `ref` names at `place` with `value`, at seq 0, as its head starts. */
  async start(this: Rendered<Writer>, place: Place, ref: string, value: Value) {
    await this.#write(place, ref, [], 0, value);
  }

  /** Rewrite the field `held` holds as its head stands at `seq`. */
  async write(this: Rendered<Writer>, held: Held, seq: number, value: Value) {
    const [first] = held.parts;
    if (first === undefined) throw missing();
    await this.#write(first, held.ref, held.parts, seq, value);
  }

  async #write(
    this: Rendered<Writer>,
    { table, rowId, field }: Place,
    ref: string,
    parts: readonly Part[],
    seq: number,
    value: Value,
  ): Promise<void> {
    const pieces = typeof value === "string" ? Spans.parts(value) : [value];
    for (const [part, piece] of pieces.entries()) {
      const doc = parts[part];
      if (doc === undefined)
        await this.db.insert("rendered", { table, rowId, field, part, ref, seq, value: piece });
      else await this.db.patch(doc._id, { seq, value: piece });
    }
    for (const doc of parts.slice(pieces.length)) await this.db.delete(doc._id);
  }

  /** A field's parts as one value: a string's pieces joined, or the one part's value. */
  static #joined(this: void, parts: readonly Part[]): Shown {
    const [first] = parts;
    if (first === undefined) throw missing();
    if (parts.length === 1) return { ref: first.ref, seq: first.seq, value: first.value };
    let value = "";
    for (const part of parts) {
      if (typeof part.value !== "string") throw missing();
      value += part.value;
    }
    return { ref: first.ref, seq: first.seq, value };
  }
}
