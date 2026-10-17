import {
  convexToJson,
  type Infer,
  type JSONValue,
  jsonToConvex,
  v,
  type Value,
} from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import type { Doc, MutationCtx, QueryCtx } from "../server";
import { type Node, Rope } from "./rope";
import { Splices } from "./splices";

/** The row a field belongs to and the field's name in it: where its rendered value is filed. */
export const placeValidator = v.object({ table: v.string(), rowId: v.string(), field: v.string() });
export type Place = Infer<typeof placeValidator>;

/** One field as its rendered documents hold it: its `fieldRef`, its head's seq and its value. */
export interface Shown {
  readonly ref: string;
  readonly seq: number;
  readonly value: Value;
}

/** A field's rendered documents, every one read, and the value they hold, as a seed rewrites it. */
export interface Held extends Shown {
  readonly rope: Rope;
}

type Db = QueryCtx["db"];
type Writer = MutationCtx["db"];

const missing = () => new EmbeddedInvariantError("sequencer: a field's rendered value");

/**
 * Each replicated row's collaborative fields as a hosted read renders them (AGENTS.md "App tables
 * and the component"): a field's head seq and value, written beside the head by the transaction
 * that starts the field and by every sequencer batch that moves it, and, for a row a replica
 * inserted, the lineage id it minted. A field's value is a string in the nodes of a tree
 * (`Rope`), a text's own and any other value's Convex JSON, so a batch rewrites the nodes its
 * change touches and no value is bounded by a document. A hosted read of a row reads its lineage
 * and starts in one index range and each field it builds in one more; no push reads them.
 */
export class Rendered<D extends Db = Db> {
  constructor(private readonly db: D) {}

  /**
   * A row's lineage id, when a replica minted it, and the `fieldRef` of each of its fields whose
   * head has moved past seq 0, by name: documents written once, so a read of them alone runs again
   * only when a field of the row starts.
   */
  async row(
    table: string,
    rowId: string,
  ): Promise<{ lineage: string | undefined; started: Map<string, string> }> {
    let lineage: string | undefined;
    const started = new Map<string, string>();
    for (const doc of await this.db
      .query("rendered")
      .withIndex("by_table_and_rowid_and_field_and_part", (q) =>
        q.eq("table", table).eq("rowId", rowId).eq("field", undefined),
      )
      .collect()) {
      if ("lineage" in doc) lineage = doc.lineage;
      else if ("start" in doc) started.set(doc.start, doc.ref);
    }
    return { lineage, started };
  }

  /** One field of a row as its documents hold it, or nothing while it has none. */
  async shown(table: string, rowId: string, field: string): Promise<Shown | undefined> {
    const nodes = new Map<number, Node>();
    for (const doc of await this.db
      .query("rendered")
      .withIndex("by_table_and_rowid_and_field_and_part", (q) =>
        q.eq("table", table).eq("rowId", rowId).eq("field", field),
      )
      .collect())
      if ("part" in doc) nodes.set(doc.part, doc);
    return nodes.size === 0 ? undefined : Rendered.#shown(nodes);
  }

  /** File that the field `doc` heads has moved past seq 0, as the transaction moving it does. */
  static async started(this: void, db: Writer, doc: Doc<"heads">): Promise<void> {
    const { table, rowId, name } = doc;
    if (table === undefined || rowId === undefined || name === undefined)
      throw new EmbeddedInvariantError("sequencer: a head with no row");
    await db.insert("rendered", { table, rowId, start: name, ref: doc.field });
  }

  /** File a row a replica inserted under the lineage id it minted. */
  async mint(this: Rendered<Writer>, table: string, rowId: string, lineage: string) {
    await this.db.insert("rendered", { table, rowId, lineage });
  }

  /**
   * Start the field `ref` names at `place` with `value`, at seq 0, as its head starts: a text's
   * own string, or any other kind's value.
   */
  async start(this: Rendered<Writer>, place: Place, ref: string, value: Value, text: boolean) {
    const rope = Rope.fresh(this.db, place, ref, !text);
    await rope.apply(Splices.of("", Rendered.#string(value, !text)));
    await rope.write(0);
  }

  /** The field `ref` names, every document of it read. */
  async field(this: Rendered<Writer>, ref: string): Promise<Held> {
    const rope = await Rope.open(this.db, ref);
    return { ref, seq: rope.seq, value: Rendered.#value(await rope.value(), rope.json), rope };
  }

  /** Rewrite the field `held` holds as its head stands at `seq`: what changed of it alone. */
  async write(this: Rendered<Writer>, held: Held, seq: number, value: Value) {
    const json = held.rope.json;
    await held.rope.apply(
      Splices.of(Rendered.#string(held.value, json), Rendered.#string(value, json)),
    );
    await held.rope.write(seq);
  }

  /** A value as its rendered documents hold it: a text's own string, or its Convex JSON. */
  static encode(this: void, value: Value): string {
    return JSON.stringify(convexToJson(value));
  }

  static #string(this: void, value: Value, json: boolean): string {
    if (json) return Rendered.encode(value);
    if (typeof value !== "string") throw missing();
    return value;
  }

  static #value(this: void, held: string, json: boolean): Value {
    return json ? jsonToConvex(JSON.parse(held) as JSONValue) : held;
  }

  /** A field as its documents hold it. */
  static #shown(this: void, nodes: ReadonlyMap<number, Node>): Shown {
    const root = nodes.get(0);
    if (root === undefined) throw missing();
    const held = Rope.join((part) => {
      const node = nodes.get(part);
      return node === undefined ? undefined : Rope.body(node);
    });
    return { ref: root.ref, seq: root.seq ?? 0, value: Rendered.#value(held, root.json === true) };
  }
}
