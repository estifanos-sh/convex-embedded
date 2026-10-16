/**
 * A field (architecture v2 §4.7): its schema's containers, each held by a handle its path resolves
 * to once, and nested in its parent's slot by its root. A map's nested keys are made with the map,
 * and a list item's or tree node's map with the placement that first places the item, kept for the
 * field's life whether the item renders or not. A container that changes marks the slots above it
 * up to the field's root; a root read rehashes only those, deepest first.
 * `crates/sequence/src/v2/field.rs` is the same.
 */
import type { Value } from "convex/values";

import { EmbeddedInvalidArgumentError, EmbeddedInvariantError } from "../../lib/error";
import { Digest, Grammar } from "../digest";
import type { Id, Writer } from "../id";
import { type Change, child, type Edit as Positional, type Path } from "../op";
import { type Kind, Schema } from "../schema";
import { type KeyedEdit, Mapping, Members } from "./keyed";
import { List, Settle } from "./list";
import type { Mint } from "./mint";
import { Edit, type EditForm, type Op } from "./ops";
import { Ids } from "./order";
import { Slots } from "./slots";
import type { Nodes } from "./store";
import type { Tag } from "./tag";
import { type Placed, type Placing, Text } from "./text";
import { type Hashes, View } from "./view";

/** A container's content. */
export type Container =
  | { readonly kind: "text"; readonly text: Text }
  | { readonly kind: "list"; readonly list: List }
  | { readonly kind: "map"; readonly map: Mapping }
  | { readonly kind: "set"; readonly set: Members }
  | { readonly kind: "count"; count: number }
  /** Absent until assigned: its map renders the key only once it is. */
  | { readonly kind: "cell"; cell: Value | undefined };

/** The slot a container fills in its parent: a map's key, or a list item's or tree node's. */
type Link = { readonly key: string } | { readonly item: Id };

const invariant = (message: string): never => {
  throw new EmbeddedInvariantError(`sequence: ${message}`);
};

/** A container a copy may change, sharing its trees until either changes them. */
const copied = (body: Container): Container => {
  switch (body.kind) {
    case "text":
      return { kind: "text", text: body.text.clone() };
    case "list":
      return { kind: "list", list: body.list.clone() };
    case "map":
      return { kind: "map", map: body.map.clone() };
    case "set":
      return { kind: "set", set: body.set.clone() };
    case "count":
      return { kind: "count", count: body.count };
    case "cell":
      return { kind: "cell", cell: body.cell };
  }
};

const isObject = (value: Value): value is { [key: string]: Value } =>
  typeof value === "object" &&
  value !== null &&
  !Array.isArray(value) &&
  !(value instanceof ArrayBuffer);

const scalars = (text: string): number => {
  let count = 0;
  for (const _ of text) count += 1;
  return count;
};

class Node {
  /** Changed since its root was last read, and so every container above it. */
  dirty = true;
  root: Uint8Array = new Uint8Array(32);

  constructor(
    readonly path: Path,
    readonly kind: Kind,
    public body: Container,
    readonly parent: readonly [number, Link] | undefined,
    /** A map's nested keys' containers. */
    public keys: Map<string, number>,
    /** The field that may change it in place. */
    readonly owner: object,
  ) {}

  copy(owner: object): Node {
    const out = new Node(
      this.path,
      this.kind,
      copied(this.body),
      this.parent,
      new Map(this.keys),
      owner,
    );
    out.dirty = this.dirty;
    out.root = this.root;
    return out;
  }
}

/** A field's containers in tables a clone shares, so a version or a `B` costs a count. */
export class Field {
  #nodes = new Slots<Node>();
  /** Each list item's or tree node's container, by its id; its node names its list. */
  #items = new Ids();
  /** The next page container a tree's sibling list takes: past every handle. */
  #spare = 2 ** 31;
  #owner: object = {};

  constructor(readonly kind: Kind) {
    this.#create([], kind, undefined);
  }

  /** The same field, its tables shared until either changes them. */
  clone(): Field {
    const out = new Field(this.kind);
    out.#nodes = this.#nodes.clone();
    out.#items = this.#items.clone();
    out.#spare = this.#spare;
    this.#owner = {};
    return out;
  }

  /** Make the container `kind` declares at `path`, and a map's nested keys with it. */
  #create(path: Path, kind: Kind, parent: readonly [number, Link] | undefined): number | undefined {
    const handle = this.#nodes.length;
    let body: Container;
    switch (kind.kind) {
      case "value":
        return undefined;
      case "text":
        body = { kind: "text", text: new Text(handle) };
        break;
      case "rich":
        body = { kind: "text", text: Text.rich(handle) };
        break;
      case "list":
        body = { kind: "list", list: new List(handle, false, kind.item.kind === "value") };
        break;
      case "tree":
        body = { kind: "list", list: new List(handle, true, false) };
        break;
      case "map":
        body = {
          kind: "map",
          map: Mapping.of(
            handle,
            new Map(kind.fields.map(([key, nested]) => [key, Schema.tag(nested)])),
          ),
        };
        break;
      case "set":
        body = { kind: "set", set: new Members(new View(handle)) };
        break;
      case "count":
        body = { kind: "count", count: 0 };
        break;
      case "cell":
        body = { kind: "cell", cell: undefined };
        break;
    }
    if (parent !== undefined) {
      const [above, link] = parent;
      if ("key" in link) this.#node(above).keys.set(link.key, handle);
      else this.#items.set(link.item, handle);
    }
    this.#nodes.push(new Node(path, kind, body, parent, new Map(), this.#owner));
    if (kind.kind === "map")
      for (const [key, nested] of kind.fields)
        this.#create(child(path, { key }), nested, [handle, { key }]);
    return handle;
  }

  /** The container at `path`: a step at a time, a map's key or a list's item. */
  #handle(path: Path): number {
    let at = 0;
    for (const step of path) {
      const next = "key" in step ? this.#held(at).keys.get(step.key) : this.#item(at, step.item);
      if (next === undefined) return invariant("a container the field does not hold");
      at = next;
    }
    return at;
  }

  /** The container of list `handle`'s item `item`. */
  #item(handle: number, item: Id): number | undefined {
    const at = this.#items.floor(item);
    const link = at === undefined ? undefined : this.#nodes.get(at).parent;
    return link !== undefined &&
      link[0] === handle &&
      "item" in link[1] &&
      link[1].item.equals(item)
      ? at
      : undefined;
  }

  #held(handle: number): Node {
    return this.#nodes.get(handle);
  }

  /** Node `handle`, this field's own to change. */
  #node(handle: number): Node {
    const held = this.#nodes.get(handle);
    if (held.owner === this.#owner) return held;
    const own = held.copy(this.#owner);
    this.#nodes.set(handle, own);
    return own;
  }

  /** The container at `path`, this field's own to change. */
  body(path: Path): Container {
    return this.#node(this.#handle(path)).body;
  }

  /** Mark `handle` changed, and the slot it fills in each container above it. */
  #touch(handle: number): void {
    let at: number | undefined = handle;
    while (at !== undefined) {
      const node = this.#node(at);
      const first = !node.dirty;
      node.dirty = true;
      const parent = node.parent;
      if (parent === undefined) break;
      const [above, link] = parent;
      const body = this.#node(above).body;
      if (body.kind === "map" && "key" in link) body.map.touch(link.key);
      else if (body.kind === "list" && "item" in link) body.list.touch(link.item);
      if (!first && this.#held(above).dirty) break;
      at = above;
    }
  }

  /** Make the containers of fresh items list `handle` placed, their plain fields from their values. */
  #fresh(handle: number, fresh: readonly (readonly [Id, Value])[]): void {
    if (fresh.length === 0) return;
    const node = this.#held(handle);
    const kind = Schema.item(node.kind);
    if (kind === undefined) return invariant("items placed outside a list");
    for (const [item, value] of fresh) {
      const made = this.#create(child(node.path, { item }), kind, [handle, { item }]);
      if (made === undefined) continue;
      const body = this.#node(made).body;
      if (body.kind === "map" && isObject(value))
        for (const [key, field] of Object.entries(value))
          body.map.apply({ kind: "assign", key, value: field });
    }
  }

  /** Apply a keyed edit; a count's is its difference (`record`) or the count it reaches. */
  static #keyed(body: Container, edit: KeyedEdit, record: boolean): KeyedEdit {
    if (body.kind === "map" && (edit.kind === "assign" || edit.kind === "unset")) {
      body.map.apply(edit);
      return edit;
    }
    if (body.kind === "set" && (edit.kind === "add" || edit.kind === "remove")) {
      body.set.apply(edit);
      return edit;
    }
    if (body.kind === "count" && edit.kind === "count") {
      body.count = record ? body.count + edit.value : edit.value;
      return { kind: "count", value: body.count };
    }
    if (body.kind === "cell" && edit.kind === "cell") {
      body.cell = edit.value;
      return edit;
    }
    if (body.kind === "cell" && edit.kind === "clear") {
      body.cell = undefined;
      return edit;
    }
    return invariant("a keyed op its container does not take");
  }

  /**
   * Place a record's edits on `placing.writer`'s branch at the head (or on a `B` they fold into),
   * its ids minted from `mint`, then the laws its placements leave: the canonical ops they become,
   * each at its container's path.
   */
  place(edits: readonly Edit[], placing: Placing, mint: Mint): (readonly [Path, Placed])[] {
    const op = { next: 0 };
    const settles = new Map<number, Settle>();
    const out: (readonly [Path, Placed])[] = [];
    for (const edit of edits) {
      const handle = this.#handle(edit.path);
      for (const placed of this.#one(handle, edit.form, placing, mint, op, settles))
        out.push([edit.path, placed]);
    }
    this.#settle(settles, placing, op, out);
    return out;
  }

  #one(
    handle: number,
    form: EditForm,
    placing: Placing,
    mint: Mint,
    op: { next: number },
    settles: Map<number, Settle>,
  ): Placed[] {
    const body = this.#node(handle).body;
    let placed: Placed[];
    if (body.kind === "text" && (form.kind === "text" || form.kind === "mark")) {
      if (form.kind === "text" && form.edit.kind === "insert") {
        const minted = mint.take(scalars(form.edit.text));
        if (!minted.equals(form.edit.first)) invariant("an insert off the record's mint walk");
      }
      placed = body.text.place(form, placing, op);
    } else if (body.kind === "list" && form.kind === "list") {
      const settle = settles.get(handle) ?? new Settle();
      settles.set(handle, settle);
      const [made, fresh] = body.list.place(form.edit, placing, mint, op, settle);
      this.#fresh(handle, fresh);
      placed = made;
    } else if (form.kind === "keyed") {
      const reached = Field.#keyed(body, form.edit, true);
      op.next += 1;
      placed = [{ op: { kind: "keyed", op: reached }, rank: 0, len: 0, scanned: 0 }];
    } else return invariant("an edit its container does not take");
    this.#touch(handle);
    return placed;
  }

  #settle(
    settles: ReadonlyMap<number, Settle>,
    placing: Placing,
    op: { next: number },
    out: (readonly [Path, Placed])[],
  ): void {
    for (const handle of [...settles.keys()].sort((a, b) => a - b)) {
      const node = this.#node(handle);
      if (node.body.kind !== "list") continue;
      const placed = node.body.list.settle(settles.get(handle) as Settle, placing, op);
      if (placed.length > 0) this.#touch(handle);
      for (const held of placed) out.push([node.path, held]);
    }
  }

  /**
   * Resolve a record's positional changes on this `B` (its writer's branch at `base`, its in-flight
   * records folded), applying each as it goes: the record's edits.
   */
  resolve(changes: readonly Positional[], placing: Placing, mint: Mint): Edit[] {
    const op = { next: 0 };
    const settles = new Map<number, Settle>();
    const out: Edit[] = [];
    changes.forEach((change, index) => {
      const handle = this.#handle(change.path);
      const body = this.#node(handle).body;
      let form: EditForm | undefined;
      if (body.kind === "text")
        form = body.text.resolveOne(index, change.change, placing, mint, op);
      else if (body.kind === "list") {
        const settle = settles.get(handle) ?? new Settle();
        settles.set(handle, settle);
        const resolved = body.list.resolve(index, change.change, placing, mint, op, settle);
        if (resolved !== undefined) {
          this.#fresh(handle, resolved[1]);
          form = { kind: "list", edit: resolved[0] };
        }
      } else {
        const edit = Field.#change(change.change);
        Field.#keyed(body, edit, true);
        op.next += 1;
        form = { kind: "keyed", edit };
      }
      this.#touch(handle);
      if (form !== undefined) out.push(new Edit(change.path, form));
    });
    this.#settle(settles, placing, op, []);
    return out;
  }

  static #change(change: Change): KeyedEdit {
    switch (change.kind) {
      case "assign":
        return { kind: "assign", key: change.key, value: change.value };
      case "unset":
        return { kind: "unset", key: change.key };
      case "add":
        return { kind: "add", value: change.value };
      case "remove":
        return { kind: "remove", value: change.value };
      case "count":
        return { kind: "count", value: change.delta };
      case "cell":
        return { kind: "cell", value: change.value };
      case "clear":
        return { kind: "clear" };
      default:
        throw new EmbeddedInvalidArgumentError("a change a keyed container does not take");
    }
  }

  /**
   * Apply another writer's canonical op under `tag`. `owner` is the writer a Head entry was written
   * for, whose own its items are.
   */
  apply(op: Op, tag: Tag, owner: Writer | undefined): void {
    const handle = this.#handle(op.path);
    const body = this.#node(handle).body;
    const form = op.form;
    if (body.kind === "text") body.text.apply(form, tag, owner);
    else if (body.kind === "list" && form.kind === "list")
      this.#fresh(handle, body.list.apply(form.op, tag, owner));
    else if (form.kind === "keyed") Field.#keyed(body, form.op, false);
    else invariant("an op its container does not take");
    this.#touch(handle);
  }

  /** The field's view root. */
  root(hashes: Hashes): Uint8Array {
    return this.#rooted(0, hashes);
  }

  /** A slot's bytes for a container: `0x01 ‖ kind ‖ root`. */
  #slot(handle: number, hashes: Hashes): Uint8Array {
    const root = this.#rooted(handle, hashes);
    return new Grammar()
      .byte(1)
      .byte(Schema.tag(this.#held(handle).kind))
      .raw(root).bytes;
  }

  #rooted(handle: number, hashes: Hashes): Uint8Array {
    const held = this.#held(handle);
    if (!held.dirty) return held.root;
    let root: Uint8Array;
    const body = held.body;
    if (body.kind === "list") {
      const slots = new Map<string, Uint8Array>();
      for (const item of body.list.stale()) {
        const at = this.#item(handle, item);
        if (at !== undefined) slots.set(item.key, this.#slot(at, hashes));
      }
      const own = this.#node(handle).body;
      if (own.kind !== "list") return invariant("a list that is not one");
      root = own.list.root(slots, hashes);
    } else if (body.kind === "map") {
      const slots = new Map<string, Uint8Array>();
      for (const key of body.map.stale()) {
        const at = held.keys.get(key);
        if (at === undefined) return invariant("a nested key the map does not hold");
        slots.set(key, this.#slot(at, hashes));
      }
      const own = this.#node(handle).body;
      if (own.kind !== "map") return invariant("a map that is not one");
      root = own.map.root(slots, hashes);
    } else {
      const tag = Schema.tag(held.kind);
      const own = this.#node(handle).body;
      if (own.kind === "text") root = own.text.root(hashes);
      else if (own.kind === "set") root = own.set.root(hashes);
      else if (own.kind === "count")
        root = Digest.root(new Grammar().byte(tag).byte(0).value(own.count));
      else if (own.kind === "cell" && own.cell !== undefined)
        root = Digest.root(new Grammar().byte(tag).byte(0).value(own.cell));
      else root = new Uint8Array(32);
    }
    const node = this.#node(handle);
    node.dirty = false;
    node.root = root;
    return root;
  }

  /**
   * Clear `writer`'s overrides and FIX 4 marks its pin `pin` has reached (§3.5), in every sequence
   * container.
   */
  expire(writer: Writer, pin: number): number {
    let gone = 0;
    for (let handle = 0; handle < this.#nodes.length; handle++) {
      const body = this.#held(handle).body;
      let held = false;
      if (body.kind === "text")
        held =
          body.text.overrides.some(
            (override) => override.writer.equals(writer) && override.placed.seq <= pin,
          ) || body.text.marks.some((mark) => mark.writer.equals(writer) && mark.seq <= pin);
      else held = body.kind === "list";
      if (!held) continue;
      const own = this.#node(handle).body;
      if (own.kind === "text") gone += own.text.expire(writer, pin);
      else if (own.kind === "list") gone += own.list.expire(writer, pin);
    }
    return gone;
  }

  /** A reclaim (§3.5): the fresh writer `to` takes `from`'s frame in every sequence container. */
  reattribute(from: Writer, to: Writer): void {
    for (let handle = 0; handle < this.#nodes.length; handle++) {
      const kind = this.#held(handle).body.kind;
      if (kind !== "text" && kind !== "list") continue;
      const own = this.#node(handle).body;
      if (own.kind === "text") own.text.reattribute(from, to);
      else if (own.kind === "list") own.list.reattribute(from, to);
    }
  }

  /**
   * Write every container's pages changed since as rows at the store's version, its stale slots
   * rebuilt first.
   */
  persist(nodes: Nodes, hashes: Hashes): void {
    this.root(hashes);
    const spare = { next: this.#spare };
    for (let handle = 0; handle < this.#nodes.length; handle++) {
      const body = this.#node(handle).body;
      if (body.kind === "text") body.text.persist(nodes, hashes);
      else if (body.kind === "list") body.list.persist(nodes, hashes, spare);
      else if (body.kind === "map") body.map.view.persist(nodes, hashes);
      else if (body.kind === "set") body.set.view.persist(nodes, hashes);
    }
    this.#spare = spare.next;
  }

  /** The value the field renders: a whole-value read. */
  value(): Value {
    return this.#render(0);
  }

  #render(handle: number): Value {
    const node = this.#held(handle);
    const body = node.body;
    switch (body.kind) {
      case "text":
        return body.text.value();
      case "list": {
        const list = body.list;
        if (list.plain) return list.items(undefined).map((item) => list.value(item) ?? null);
        if (list.tree) return this.#forest(handle, list, undefined, new Set());
        return list.items(undefined).map((item) => this.#rendered(handle, item));
      }
      case "map": {
        const out: { [key: string]: Value } = {};
        for (const [key, value] of body.map.plain) out[key] = value;
        for (const [key, at] of node.keys) {
          const nested = this.#held(at).body;
          if (nested.kind === "cell" && nested.cell === undefined) continue;
          out[key] = this.#render(at);
        }
        return out;
      }
      case "set":
        return body.set.members();
      case "count":
        return body.count;
      case "cell":
        return body.cell ?? null;
    }
  }

  /** A list item or tree node as it renders: its map and its `_id`. */
  #rendered(handle: number, item: Id): Value {
    const at = this.#item(handle, item);
    if (at === undefined) return invariant("an item with no container");
    const value = this.#render(at);
    if (isObject(value)) value._id = item.text;
    return value;
  }

  /**
   * The nodes list `parent` renders, each with its children: a walk that visits each node once, so a
   * cycle a view holds still ends.
   */
  #forest(handle: number, list: List, parent: Id | undefined, seen: Set<string>): Value[] {
    const out: Value[] = [];
    for (const item of list.items(parent)) {
      if (seen.has(item.key)) continue;
      seen.add(item.key);
      const node = this.#rendered(handle, item);
      const children = this.#forest(handle, list, item, seen);
      if (isObject(node)) node.children = children;
      out.push(node);
    }
    return out;
  }

  /** The list or tree at `path`, this field's own to change (to collect). */
  list(path: Path): List {
    const body = this.#node(this.#handle(path)).body;
    return body.kind === "list" ? body.list : invariant("a container that is no list");
  }
}
