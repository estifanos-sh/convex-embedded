import { type JSONValue, jsonToConvex, type Value } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import type { Doc, MutationCtx, QueryCtx } from "../server";
import type { Fresh, Head } from "./fields";
import { type Node, Rope, type Root } from "./rope";
import type { Place } from "./shown";
import type { Count } from "./store";
import type { Copy, Rope as RopeLaw } from "../../../../../docs/spec/storage/component/rendered.md";

/** One field as its rendered documents hold it: its `fieldRef`, its head's seq and its value. */
export interface Shown {
  readonly ref: string;
  readonly seq: number;
  readonly value: Value;
}

type Db = QueryCtx["db"];
type Writer = MutationCtx["db"];

/**
 * Each replicated row's collaborative fields as a hosted read renders them
 * ({@link Copy}, {@link RopeLaw}): a field's head seq and value, written beside the head by the transaction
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

  async held(head: Head): Promise<string | undefined> {
    const root = head.rendered;
    if (root === undefined) return undefined;
    const nodes = new Map<number, Root | Node>([[0, root]]);
    if (root.parts !== undefined)
      for (const doc of await this.#nodes(head.field)) nodes.set(doc.part, doc);
    return Rope.join((part) => {
      const node = nodes.get(part);
      return node === undefined ? undefined : Rope.body(node);
    });
  }

  /**
   * The field `head` heads as its rendered copy holds it: its root from the head, the nodes below
   * it in one range when it has any; nothing while the head holds no root.
   */
  async shown(head: Head): Promise<Shown | undefined> {
    const held = await this.held(head);
    if (held === undefined) return undefined;
    return {
      ref: head.field,
      seq: head.seq,
      value: Rendered.#value(held, head.rendered?.json === true),
    };
  }

  async #nodes(ref: string): Promise<Extract<Doc<"rendered">, { part: number }>[]> {
    const docs = await this.db
      .query("rendered")
      .withIndex("by_ref_and_part", (q) => q.eq("ref", ref).gt("part", 0))
      .collect();
    return docs.filter((doc) => "part" in doc);
  }

  async again(
    this: Rendered<Writer>,
    head: Head,
    json: string,
  ): Promise<{ readonly count: Count; readonly root: Root }> {
    const { table, rowId, name } = head;
    if (table === undefined || rowId === undefined || name === undefined)
      throw new EmbeddedInvariantError("audit: a head with no row");
    for (const node of await this.#nodes(head.field)) await this.db.delete(node._id);
    return await this.start({ table, rowId, field: name }, head.field, json);
  }

  /** File that the field `doc` heads has moved past seq 0, as the transaction moving it does. */
  static async started(this: void, db: Writer, doc: Head | Fresh): Promise<void> {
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
   * Start the field `ref` names at `place`, at seq 0, as its head starts: `json`, its value as its
   * rendered copy holds it (`Field.json`).
   */
  async start(
    this: Rendered<Writer>,
    place: Place,
    ref: string,
    json: string,
  ): Promise<{ readonly count: Count; readonly root: Root }> {
    const rope = Rope.fresh(this.db, place, ref, true);
    await rope.apply([{ at: 0, del: 0, text: json }]);
    return await rope.write();
  }

  static #value(this: void, held: string, json: boolean): Value {
    if (!json) return held;
    // Without a reviver, `JSON.parse` yields nothing outside `JSONValue`.
    const parsed: JSONValue = JSON.parse(held);
    return jsonToConvex(parsed);
  }
}
