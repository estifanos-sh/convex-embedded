import { type JSONValue, jsonToConvex, type Value } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import type { Doc, Id, MutationCtx, QueryCtx } from "../server";
import type { Head } from "./fields";
import type { Kind } from "../../sequence/schema";
import { type Body, type Lazy, type Node, Rope, type Root } from "./rope";
import type { Place } from "./shown";
import type { Count } from "./store";
import type {
  Copy,
  Outline,
  Rope as RopeLaw,
} from "../../../../../docs/spec/storage/component/rendered.md";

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
 * that starts the field and by every sequencer batch that moves it. A field's value is a string in
 * the nodes of a tree (`Rope`), a text's own and any other value's Convex JSON, so a batch rewrites
 * the nodes its change touches and no value is bounded by a document; no push reads them.
 */
export class Rendered<D extends Db = Db> {
  constructor(private readonly db: D) {}

  async held(head: Head): Promise<string | undefined> {
    return (await this.#read(head))?.held;
  }

  async #read(
    head: Head,
  ): Promise<{ readonly held: string; readonly nodes: Doc<"rendered">[] } | undefined> {
    const root = head.rendered;
    if (root === undefined) return undefined;
    const docs = root.parts === undefined ? [] : await this.#nodes(head.field);
    const nodes = new Map<number, Root | Node>([[0, root]]);
    for (const doc of docs) nodes.set(doc.part, doc);
    const held = Rope.join((part) => {
      const node = nodes.get(part);
      return node === undefined ? undefined : Rope.body(node);
    });
    return { held, nodes: docs };
  }

  /**
   * The field `head` heads as its rendered copy holds it: its root from the head, the nodes below
   * it in one range when it has any; nothing while the head holds no root.
   */
  async shown(head: Head): Promise<Shown | undefined> {
    return (await this.read(head))?.shown;
  }

  /** {@link shown}, and the documents below its root it read. */
  async read(
    head: Head,
  ): Promise<{ readonly shown: Shown; readonly rows: Id<"rendered">[] } | undefined> {
    const read = await this.#read(head);
    if (read === undefined) return undefined;
    const value = Rendered.#value(read.held, head.rendered?.json === true);
    return {
      shown: { ref: head.field, seq: head.seq, value },
      rows: read.nodes.map((node) => node._id),
    };
  }

  /** {@link Outline} */
  async outline(
    head: Head,
    kind: Kind,
  ): Promise<(Shown & { readonly lazy?: readonly Lazy[] }) | undefined> {
    const root = head.rendered;
    if (
      root === undefined ||
      (kind.kind !== "list" && kind.kind !== "tree" && kind.kind !== "set" && kind.kind !== "map")
    )
      return await this.shown(head);
    const { json, lazy } = await Rope.outline(root, kind, async (parts) => {
      const read = new Map<number, Body>();
      for (const node of await Promise.all(parts.map((part) => this.#node(head.field, part))))
        read.set(node.part, Rope.body(node));
      return read;
    });
    return {
      ref: head.field,
      seq: head.seq,
      value: Rendered.#value(json, root.json === true),
      ...(lazy.length === 0 ? {} : { lazy }),
    };
  }

  async #node(ref: string, part: number): Promise<Doc<"rendered">> {
    const node = await this.db
      .query("rendered")
      .withIndex("by_ref_and_part", (q) => q.eq("ref", ref).eq("part", part))
      .unique();
    if (node === null) throw new EmbeddedInvariantError("sequencer: a field's rendered node");
    return node;
  }

  async #nodes(ref: string): Promise<Doc<"rendered">[]> {
    return await this.db
      .query("rendered")
      .withIndex("by_ref_and_part", (q) => q.eq("ref", ref).gt("part", 0))
      .collect();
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
