/**
 * A field ({@link Nesting}): its schema's containers, each held by a handle its path resolves
 * to once, and nested in its parent's slot by its root. A map's nested keys are made with the map,
 * and a list item's or tree node's map with the placement that first places the item, kept for the
 * field's life whether the item renders or not. A container that changes marks the slots above it
 * up to the field's root; a root read rehashes only those, deepest first.
 * `crates/sequence/src/v2/field.rs` is the same.
 */
import { convexToJson, type Value } from "convex/values";

import {
  EmbeddedInadmissibleError,
  EmbeddedInvalidArgumentError,
  EmbeddedInvariantError,
  EmbeddedUnloadedError,
} from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { Digest, Grammar } from "../digest";
import { Id, type Writer } from "../id";
import { type Change, child, type Edit as Positional, type Path } from "../op";
import type { Base } from "../diff";
import { type Kind, Schema } from "../schema";
import { Values } from "../values";
import { Aliases } from "./aliases";
import { Codec } from "./codec";
import { Held, OWN } from "./held";
import { Inline } from "./inline";
import { find, Mapping, Members, whole } from "./keyed";
import { FOLD } from "./integrate";
import { Lane } from "./lane";
import { type Keyed, List, Miss, Settle, type Sibling, UNWRITTEN, written } from "./list";
import type { Mint } from "./mint";
import type { Run } from "./run";
import { Edit, type EditForm, type KeyedEdit, type ListEdit, Op } from "./ops";
import { Ids, type Order } from "./order";
import { decodeRoots, encodeRoots, readRoots } from "./roots";
import { Starts } from "../starts";
import { Slots } from "./slots";
import {
  BUDGET,
  type Key as PageKey,
  type Locator,
  type Nodes,
  type Page,
  Need,
  Pages,
  type Position,
} from "./store";
import { Tag } from "./tag";
import { type Lists, type Placed, type Placing, type Roots, Text } from "./text";
import { Hashes, Item, type Leaf, Row, View } from "./view";
import type { Drop, Purge as PurgeLaw } from "../../../../../docs/spec/fields/drops.yaml";
import type { Nesting } from "../../../../../docs/spec/fields/kinds.yaml";
import type { Aliases as AliasesLaw } from "../../../../../docs/spec/sync/reclaim.yaml";
import type { Claimed } from "../../../../../docs/spec/fields/conflicts.yaml";
import type { Json } from "../../../../../docs/spec/storage/component/rendered.md";
import type { History, Paged } from "../../../../../docs/spec/storage/component/trees.md";

/** A container's content. */
export type Container =
  | { readonly kind: "text"; readonly text: Text }
  | { readonly kind: "list"; readonly list: List }
  | { readonly kind: "map"; readonly map: Mapping }
  | { readonly kind: "set"; readonly set: Members }
  /** Beside it, the seq of the newest fold that added to it (`#keyed`), 0 for none. */
  | { readonly kind: "count"; count: number; claim: number }
  /**
   * Absent until assigned: its map renders the key only once it is. Beside it, the seq of the fold
   * that claimed it (`#keyed`), 0 for none.
   */
  | { readonly kind: "cell"; cell: Value | undefined; claim: number };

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
      return { kind: "count", count: body.count, claim: body.claim };
    case "cell":
      return { kind: "cell", cell: body.cell, claim: body.claim };
  }
};

const isObject = (value: Value): value is { [key: string]: Value } =>
  typeof value === "object" &&
  value !== null &&
  !Array.isArray(value) &&
  !(value instanceof ArrayBuffer);

/** A directory entry's first byte: a container's tops, a sibling list's, or a tree's run of keys. */
const CONTAINER = 0;
const SIBLING_ENTRY = 1;
const RUN_ENTRY = 2;
/** A map's or set's entry form: the tops of its rows, or its leaves. */
const ROWS = 0;
const LEAVES = 1;
/** The byte after a list's path in a sibling list's directory key, and in a run's. */
const SIBLING = 2;
const RUN = 3;

/** The page keys a version's tops name. */
const tops = (roots: Roots): PageKey[] => {
  const out: PageKey[] = [];
  if (roots.order !== undefined) out.push(roots.order.key);
  if (roots.view?.node.kind === "page") out.push(roots.view.node.key);
  if (roots.marks?.node.kind === "page") out.push(roots.marks.node.key);
  if (roots.starts?.node.kind === "page") out.push(roots.starts.node.key);
  return out;
};

/** A view opened from its top item, every page read through `nodes`. */
const opened = (
  container: number,
  nodes: Nodes,
  top: Item | undefined,
  tree?: "directory",
): View => {
  const view = View.open(container, top, tree);
  const keys = top?.node.kind === "page" ? [top.node.key] : [];
  Pages.walk(nodes, keys, (page, key) => view.load(Pages.view(page), key));
  return view;
};

/**
 * Whether a value of nesting `nesting` fits at `depth`: a render that crosses Convex's bound on a
 * value's nesting, which merges of writes each within it can reach, is refused `limitExceeded`,
 * measured as it renders, so a deep tree's walk also stops there.
 */
const fits = (depth: number, nesting: number): void => {
  if (depth + nesting > LIMITS.valueNesting)
    throw new EmbeddedInadmissibleError("limitExceeded", {
      message: `a collaborative value nested past ${LIMITS.valueNesting} levels`,
    });
};

/** A plain value's Convex JSON, refused past the nesting bound at `depth` (`fits`). */
const encoded = (depth: number, value: Value): string => {
  fits(depth, Values.nesting(value));
  return JSON.stringify(convexToJson(value));
};

/**
 * One edit of a field's rendered JSON (`Field.edits`), at `path`, the member indices from the
 * value to the container it edits as the JSON before it renders them: the whole value there, or
 * that container's members `from..to` replaced by `members`, each `"key":value` in a map's object.
 */
export type Spliced =
  | { readonly path: readonly number[]; readonly value: string }
  | {
      readonly path: readonly number[];
      readonly from: number;
      readonly to: number;
      readonly members: readonly string[];
    };

const scalars = (text: string): number => {
  let count = 0;
  for (const _ of text) count += 1;
  return count;
};

/**
 * The owner of a node as the version a field was opened from holds it, which no field changes in
 * place: the first change copies it, and the copy keeps it as its `origin` (`Field.edits`).
 */
const PRISTINE: object = Object.freeze({});

class Node {
  /** The node as the version held it, for a copy of one a field opened. */
  origin: Node | undefined;
  /** Changed since its root was last read, and so every container above it. */
  dirty = true;
  /** Changed since it was last written, and so every container above it. */
  unsaved = true;
  /** Its root as last read; none for a restored node, whose root is read when first asked. */
  root: Uint8Array | undefined;
  /** What it renders, kept once read; never kept for one that holds a list. */
  shown: Value | undefined;
  /** Whether its directory entry holds its pages (`Inline`). */
  inline = false;

  constructor(
    readonly path: Path,
    readonly kind: Kind,
    public body: Container,
    readonly parent: readonly [number, Link] | undefined,
    public keys: Map<string, number> | undefined,
    /** The field that may change it in place. */
    public owner: object,
  ) {}

  copy(owner: object): Node {
    const out = new Node(
      this.path,
      this.kind,
      copied(this.body),
      this.parent,
      this.keys === undefined ? undefined : new Map(this.keys),
      owner,
    );
    out.dirty = this.dirty;
    out.unsaved = this.unsaved;
    out.root = this.root;
    out.shown = this.shown;
    out.inline = this.inline;
    out.origin = this.owner === PRISTINE ? this : this.origin;
    return out;
  }
}

/**
 * What a field opened in part reads its containers through (`Field.lazy`): the version's pages,
 * the id index its lists' and texts' orders place ids by, and each history container's sequences'
 * overrides and marks by their order's page container, by its directory key (`Field.lists`).
 */
interface Lazy {
  readonly nodes: Nodes;
  readonly locator: Locator | undefined;
  /** The version's directory top page, when its tops name one. */
  readonly directory: PageKey | undefined;
  readonly listed: ReadonlyMap<string, ReadonlyMap<number, Lists>>;
  /** The parents of each tree's sibling lists `listed` names, by the tree's directory key. */
  readonly siblings: ReadonlyMap<string, readonly (Id | undefined)[]>;
  /** Each paged tree's path, by its page container ({@link Paged}). */
  readonly trees: Map<number, Path>;
  /**
   * Each sibling list a paged tree read from the directory after its open, as the version holds
   * it, by its directory key; `null` for one the directory holds none of. What `edits` reads the
   * version's list from where the version's copy of the tree never read it.
   */
  readonly versioned: Map<string, Sibling | null>;
  /**
   * Each container as the version holds it, by its directory key, made once for every clone, so a
   * clone a load signal cut short leaves what it read for the next one (`Restored`).
   */
  readonly restored: Map<string, Restored>;
  /** The path of the container each page container's pages fill, by that page container. */
  readonly opened: Map<number, Path>;
  /**
   * The next page container no clone of the field took: each takes from it, so a container one
   * restored and another takes up holds a number no other of them gave out.
   */
  next: number;
}

/**
 * A container as a version's directory entry restores it: its body, which no field changes in
 * place, whether its entry holds its pages, its root, and the page container past those it took.
 */
interface Restored {
  readonly body: Container;
  readonly inline: boolean;
  /** Its root, read when first asked in a field opened in part. */
  readonly root: Uint8Array | undefined;
  readonly next: number;
}

const UNNESTED: ReadonlyMap<string, number> = new Map();

/** No overrides and no marks. */
const UNLISTED: Lists = [[], []];

/** A directory key as a map key. */
const named = (key: Uint8Array): string => String.fromCharCode(...key);

/** The magnitude within which an integer sum is exact in any order. */
const EXACT = 2 ** 53;

/** A field's containers in tables a clone shares, so a version or a `B` costs a count. */
export class Field implements Base {
  #nodes = new Slots<Node>();
  #since: Field | undefined;
  /** Each list item's or tree node's container, by its id; its node names its list. */
  #items = new Ids();
  /**
   * The next page container a container or a tree's sibling list writes its pages under: handles
   * differ across replicas and reopens, page containers never change.
   */
  #next = 0;
  /** Every container and sibling list by path, with the tops its pages are read from. */
  #directory = View.of(0, "directory");
  #owner: object = {};
  /**
   * The sequence containers that may hold a tombstone, a dropped run, an override or an
   * own-authored-delete mark: joined by a change, left once collection or expiry finds one holding
   * none, so they visit what history holds, never every container.
   */
  #history = new Starts();
  /**
   * Each writer's sequence containers that may hold its overrides or own-authored-delete marks:
   * joined by its own placement, left once its expiry finds one holding none.
   */
  #holding = new Map<string, { readonly writer: Writer; readonly handles: Starts }>();
  /** The containers changed since they were last written. */
  #changed = new Starts();
  /** What an open in part reads containers through, as a step first reaches each. */
  #lazy: Lazy | undefined;
  /** Whether every container the version's lists name is restored, its history filed (`#indexed`). */
  #listed = false;
  /** The reclaims taken over every container (`reclaim`), kept beside the tops (`lists`). */
  #reclaims = Aliases.empty;
  /** The directory entries a persist's containers wrote (`stage`), filed by the next `persist`. */
  #staged: (readonly [Uint8Array, Uint8Array | undefined, boolean])[] = [];

  constructor(
    readonly kind: Kind,
    empty = true,
  ) {
    if (empty) this.#create([], kind, undefined);
  }

  /** The same field, its tables shared until either changes them. */
  clone(): Field {
    const out = new Field(this.kind, false);
    out.#nodes = this.#nodes.clone();
    out.#items = this.#items.clone();
    out.#next = this.#next;
    out.#directory = this.#directory.clone();
    out.#history = this.#history.clone();
    out.#changed = this.#changed.clone();
    out.#lazy = this.#lazy;
    out.#listed = this.#listed;
    out.#reclaims = this.#reclaims;
    out.#staged = [...this.#staged];
    out.#holding = new Map(
      Array.from(this.#holding, ([hex, { writer, handles }]) => [
        hex,
        { writer, handles: handles.clone() },
      ]),
    );
    this.#owner = {};
    return out;
  }

  static #nested(
    this: void,
    fields: readonly (readonly [string, Kind])[],
  ): ReadonlyMap<string, number> {
    if (fields.length === 0) return UNNESTED;
    return new Map(fields.map(([key, nested]) => [key, Schema.tag(nested)]));
  }

  /** Make the container `kind` declares at `path`, and a map's nested keys with it. */
  #create(path: Path, kind: Kind, parent: readonly [number, Link] | undefined): number | undefined {
    if (kind.kind === "value") return undefined;
    const handle = this.#nodes.length;
    const page = this.#take();
    let body: Container;
    switch (kind.kind) {
      case "text":
        body = { kind: "text", text: new Text(page) };
        break;
      case "rich":
        body = { kind: "text", text: Text.rich(page) };
        break;
      case "list":
        body = { kind: "list", list: new List(page, false, kind.item.kind === "value") };
        break;
      case "tree":
        body = { kind: "list", list: new List(page, true, false) };
        break;
      case "map":
        body = { kind: "map", map: Mapping.of(page, Field.#nested(kind.fields)) };
        break;
      case "set":
        body = { kind: "set", set: new Members(new View(page)) };
        break;
      case "count":
        body = { kind: "count", count: 0, claim: 0 };
        break;
      case "cell":
        body = { kind: "cell", cell: undefined, claim: 0 };
        break;
    }
    if (parent !== undefined) {
      const [above, link] = parent;
      if ("key" in link) this.#nests(above).set(link.key, handle);
      else this.#items.set(link.item, handle);
    }
    this.#nodes.push(new Node(path, kind, body, parent, undefined, this.#owner));
    this.#changed.set(handle, 1);
    if (kind.kind === "map")
      for (const [key, nested] of kind.fields)
        this.#create(child(path, { key }), nested, [handle, { key }]);
    return handle;
  }

  /** The next page container: past every one the field or a clone of its open took. */
  #take(): number {
    const lazy = this.#lazy;
    const at = Math.max(this.#next, lazy?.next ?? 0);
    this.#next = at + 1;
    if (lazy !== undefined) lazy.next = at + 1;
    return at;
  }

  /** The container at `path`: a step at a time, a map's key or a list's item. */
  #handle(path: Path): number {
    const at = this.#find(path);
    return at ?? invariant("a container the field does not hold");
  }

  /** The container at `path`, or none the field holds there. */
  #find(path: Path): number | undefined {
    this.#top();
    let at = 0;
    for (const step of path) {
      const next = "key" in step ? this.#key(at, step.key) : this.#item(at, step.item);
      if (next === undefined) return undefined;
      at = next;
    }
    return at;
  }

  /** The root container, restored first in a field opened in part. */
  #top(): void {
    if (this.#nodes.length === 0 && this.#restored([]) === undefined)
      invariant("a field with no root container");
  }

  /** The container of map `handle`'s nested key `key`. */
  #key(handle: number, key: string): number | undefined {
    const node = this.#held(handle);
    return node.keys?.get(key) ?? this.#restored(child(node.path, { key }));
  }

  /** Every nested key's container of map `handle`, each restored. */
  #keys(handle: number): (readonly [string, number])[] {
    const node = this.#held(handle);
    if (this.#lazy !== undefined && node.kind.kind === "map")
      for (const [key, nested] of node.kind.fields)
        if (nested.kind !== "value") this.#key(handle, key);
    return [...(this.#held(handle).keys ?? [])];
  }

  /** The container of list `handle`'s item `item`. */
  #item(handle: number, item: Id): number | undefined {
    return (
      this.#child(handle, { item }) ?? this.#restored(child(this.#held(handle).path, { item }))
    );
  }

  /** The container a step from `handle` reaches, when the field holds it: none restored. */
  #child(handle: number, step: Path[number]): number | undefined {
    if ("key" in step) return this.#held(handle).keys?.get(step.key);
    const at = this.#items.floor(step.item);
    const link = at === undefined ? undefined : this.#nodes.get(at).parent;
    return link !== undefined &&
      link[0] === handle &&
      "item" in link[1] &&
      link[1].item.equals(step.item)
      ? at
      : undefined;
  }

  /**
   * The directory pages a step to each container `paths` name reads unloaded, past the containers
   * the field holds ({@link Lazy}): work stepping to them loads them first, a level a round, and
   * runs once rather than once a page.
   */
  unloaded(paths: readonly Path[]): PageKey[] {
    if (this.#lazy === undefined) return [];
    const keys = new Map<string, Uint8Array>();
    const want = (path: Path): void => {
      const key = Bytes.encode((out) => Field.#entry(out, path));
      keys.set(named(key), key);
    };
    for (const path of paths) {
      let at = this.#nodes.length === 0 ? undefined : 0;
      if (at === undefined) want([]);
      for (let end = 1; end <= path.length; end++) {
        const step = path[end - 1];
        if (step === undefined) break;
        at = at === undefined ? undefined : this.#child(at, step);
        if (at === undefined) want(path.slice(0, end));
      }
      const kind = Schema.at(this.kind, path)?.kind;
      if (at === undefined && (kind === "list" || kind === "tree")) {
        const key = Field.#sibling(path, undefined);
        keys.set(named(key), key);
      }
    }
    return this.#directory.unloaded(
      Array.from(keys.values(), (sought) => (key: Uint8Array) => Values.bytes(key, sought) < 0),
    );
  }

  /**
   * Signal together the directory pages a lookup of each entry of `keys` steps into unloaded, so
   * a step reading many entries runs again once a level, not once an entry.
   */
  #entries(keys: readonly Uint8Array[]): void {
    if (this.#lazy === undefined || keys.length === 0) return;
    const [first, ...also] = this.#directory.unloaded(
      keys.map((sought) => (key: Uint8Array) => Values.bytes(key, sought) < 0),
    );
    if (first !== undefined) throw new EmbeddedUnloadedError(Need.page(first, also));
  }

  #held(handle: number): Node {
    return this.#nodes.get(handle);
  }

  #nests(handle: number): Map<string, number> {
    const node = this.#node(handle);
    node.keys ??= new Map();
    return node.keys;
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
    const kind = this.#held(handle).body.kind;
    if (kind === "text" || kind === "list") this.#history.set(handle, 1);
    for (let at: number | undefined = handle; at !== undefined;) {
      const node = this.#node(at);
      if (Field.#lists(node.kind)) break;
      node.shown = undefined;
      at = node.parent?.[0];
    }
    let at: number | undefined = handle;
    while (at !== undefined) {
      const node = this.#node(at);
      const first = !node.dirty || !node.unsaved;
      node.dirty = true;
      node.unsaved = true;
      this.#changed.set(at, 1);
      const parent = node.parent;
      if (parent === undefined) break;
      const [above, link] = parent;
      const body = this.#node(above).body;
      if (body.kind === "map" && "key" in link) body.map.touch(link.key);
      else if (body.kind === "list" && "item" in link) body.list.touch(link.item);
      const held = this.#held(above);
      if (!first && held.dirty && held.unsaved) break;
      at = above;
    }
  }

  /** `handle` changed since it was last written. */
  #save(handle: number): void {
    this.#node(handle).unsaved = true;
    this.#changed.set(handle, 1);
  }

  /** `writer` may hold overrides or own-authored-delete marks in `handle`. */
  #hold(handle: number, writer: Writer): void {
    let held = this.#holding.get(writer.hex);
    if (held === undefined)
      this.#holding.set(writer.hex, (held = { writer, handles: new Starts() }));
    held.handles.set(handle, 1);
  }

  /** Whether sequence container `handle` holds no tombstone, dropped run, override or mark. */
  #settled(handle: number): boolean {
    const body = this.#held(handle).body;
    if (body.kind === "list") return body.list.settled;
    if (body.kind !== "text") return true;
    const text = body.text;
    return (
      text.order.total === text.order.visible &&
      text.overrides.length === 0 &&
      text.marks.length === 0
    );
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
          body.map.apply({ kind: "assign", key, value: field }, 0);
    }
  }

  /**
   * Apply a keyed edit, a fold's under its `claim` (its seq, past `FOLD`), an entry's (`claim` 0)
   * leaving a slot a fold claimed ({@link Claimed}); a count's is its
   * difference, which any order sums alike while every count it passes is an integer within 2^53:
   * an entry applied after a fold's past that refuses, so the overlay is folded again.
   */
  static #keyed(body: Container, edit: KeyedEdit, claim: number): void {
    if (body.kind === "map" && (edit.kind === "assign" || edit.kind === "unset"))
      body.map.apply(edit, claim);
    else if (body.kind === "set" && (edit.kind === "add" || edit.kind === "remove"))
      body.set.apply(edit, claim);
    else if (body.kind === "count" && edit.kind === "count") {
      const sum = body.count + edit.value;
      if (
        claim === 0 &&
        body.claim > 0 &&
        [body.count, edit.value, sum].some((n) => Math.abs(n) > EXACT)
      )
        invariant("a count no order sums exactly");
      body.count = sum;
      if (claim > 0) body.claim = claim;
    } else if (body.kind === "cell" && (edit.kind === "cell" || edit.kind === "clear")) {
      if (claim === 0 && body.claim > 0) return;
      body.cell = edit.kind === "cell" ? edit.value : undefined;
      body.claim = claim;
    } else invariant("a keyed op its container does not take");
  }

  /** The claim a fold placed at `placing` holds a keyed slot by: its seq, none at the head. */
  static #claim(placing: Placing): number {
    return placing.seq >= FOLD ? placing.seq : 0;
  }

  /**
   * Place a record's edits on `placing.writer`'s branch at the head (or on a `B` they fold into),
   * its ids minted from `mint`, then the laws its placements leave: the canonical ops they become,
   * each at its container's path.
   */
  place(edits: readonly Edit[], placing: Placing, mint: Mint): (readonly [Path, Placed])[] {
    this.#reads(edits, placing, mint);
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

  /**
   * Signal together what each paged tree `edits` place into reads (`List.reads`), before any is
   * placed: a container under an item the record mints is one no list holds yet.
   */
  #reads(edits: readonly Edit[], placing: Placing, mint: Mint): void {
    if (this.#lazy === undefined) return;
    const { writer, clock } = mint;
    const fresh = (item: Id): boolean => item.writer.equals(writer) && item.clock >= clock;
    const lists = new Map<number, ListEdit[]>();
    for (const edit of edits) {
      if (edit.form.kind !== "list") continue;
      if (edit.path.some((step) => "item" in step && fresh(step.item))) continue;
      const handle = this.#handle(edit.path);
      const held = lists.get(handle);
      if (held === undefined) lists.set(handle, [edit.form.edit]);
      else held.push(edit.form.edit);
    }
    for (const [handle, held] of lists) {
      const body = this.#held(handle).body;
      if (body.kind === "list") body.list.reads(held, fresh, placing.seq < FOLD);
    }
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
      Field.#keyed(body, form.edit, Field.#claim(placing));
      op.next += 1;
      placed = [{ op: { kind: "keyed", op: form.edit }, rank: 0, len: 0, visits: 0 }];
    } else return invariant("an edit its container does not take");
    this.#touch(handle);
    if (placing.own) this.#hold(handle, placing.writer);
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
      if (placed.length > 0) {
        this.#touch(handle);
        if (placing.own) this.#hold(handle, placing.writer);
      }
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
        Field.#keyed(body, edit, Field.#claim(placing));
        op.next += 1;
        form = { kind: "keyed", edit };
      }
      this.#touch(handle);
      if (placing.own) this.#hold(handle, placing.writer);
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
    else if (body.kind === "list" && form.kind === "drop")
      for (const [first, len] of form.runs) body.list.dropIds(first, len, tag.seq);
    else if (form.kind === "keyed") Field.#keyed(body, form.op, 0);
    else invariant("an op its container does not take");
    this.#touch(handle);
  }

  /** The field's view root. */
  root(hashes: Hashes): Uint8Array {
    this.#top();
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
    if (!held.dirty) {
      // A clean node changes nowhere, so its root is the version's for every clone that shares it.
      held.root ??= Field.#kept(Field.#digest(held.kind, held.body, new Map(), hashes), hashes);
      return held.root;
    }
    const slots = new Map<string, Uint8Array>();
    const body = held.body;
    if (body.kind === "list") {
      const stale = body.list.stale();
      if (Schema.item(held.kind)?.kind !== "value")
        this.#entries(
          stale.flatMap((item) =>
            this.#child(handle, { item }) === undefined
              ? [Bytes.encode((out) => Field.#entry(out, child(held.path, { item })))]
              : [],
          ),
        );
      for (const item of stale) {
        const at = this.#item(handle, item);
        if (at !== undefined) slots.set(item.key, this.#slot(at, hashes));
      }
    } else if (body.kind === "map")
      for (const key of body.map.stale()) {
        const at = this.#key(handle, key);
        if (at === undefined) return invariant("a nested key the map does not hold");
        slots.set(key, this.#slot(at, hashes));
      }
    const node = this.#node(handle);
    const root = Field.#kept(Field.#digest(node.kind, node.body, slots, hashes), hashes);
    node.dirty = false;
    node.root = root;
    return root;
  }

  static #kept(this: void, root: Uint8Array, hashes: Hashes): Uint8Array {
    const kept = hashes.digest();
    kept.set(root);
    return kept;
  }

  /** A container's root, its stale items' or nested keys' slots in `slots` (`#slot`). */
  static #digest(
    this: void,
    kind: Kind,
    body: Container,
    slots: ReadonlyMap<string, Uint8Array>,
    hashes: Hashes,
  ): Uint8Array {
    switch (body.kind) {
      case "list":
        return body.list.root(slots, hashes);
      case "map":
        return body.map.root(slots, hashes);
      case "text":
        return body.text.root(hashes);
      case "set":
        return body.set.root(hashes);
      case "count":
        return Digest.root(new Grammar().byte(Schema.tag(kind)).byte(0).value(body.count));
      case "cell":
        return body.cell === undefined
          ? new Uint8Array(32)
          : Digest.root(new Grammar().byte(Schema.tag(kind)).byte(0).value(body.cell));
    }
  }

  /** Every sequence container's orders: a text's, or each of a list's or tree's sibling lists. */
  #orders(handle: number): Order[] {
    const body = this.#held(handle).body;
    if (body.kind === "text") return [body.text.order];
    if (body.kind === "list") return body.list.history().map((sibling) => sibling.order);
    return [];
  }

  /**
   * Purge every dropped run no record standing at or past `pin` can read ({@link PurgeLaw}),
   * in every sequence container.
   */
  purge(pin: number): void {
    this.#indexed();
    for (const handle of this.#history.keys()) {
      const body = this.#node(handle).body;
      let purged = false;
      if (body.kind === "text") purged = body.text.purge(pin);
      else if (body.kind === "list") purged = body.list.collect(pin);
      if (purged) this.#save(handle);
      if (this.#settled(handle)) this.#history.unfile(handle, handle);
    }
  }

  /**
   * The drops {@link Drop} allows at the head, one op a sequence container: every scalar
   * or placement taken out (deleted, or retracted) at or below both `floor` and `low` (the oldest
   * base a queued record stands on), in a run no placement past the floor names; by path, for a
   * handle is the order a version restored or made its container in.
   */
  drops(floor: number, low: number): Op[] {
    this.#indexed();
    const out: Op[] = [];
    for (const handle of this.#history.keys()) {
      const runs: (readonly [Id, number])[] = [];
      for (const order of this.#orders(handle))
        for (let at = 0; ;) {
          const found = order.find(
            at,
            order.total,
            (summary) => summary.due <= floor,
            (run) =>
              run.dropped === undefined &&
              run.named <= floor &&
              (run.taken ?? Number.POSITIVE_INFINITY) <= Math.min(floor, low),
            false,
          );
          if (found === undefined) break;
          const spot = order.seek(found);
          if (spot === undefined)
            throw new EmbeddedInvariantError("sequence: a tombstone past the order");
          const taken = Field.#taken(spot.run, Math.min(floor, low));
          if (taken !== undefined) {
            const from = Math.max(taken[0], spot.offset);
            if (taken[1] > from) runs.push([spot.run.first.add(from), taken[1] - from]);
          }
          at = found + spot.run.len - spot.offset;
        }
      if (runs.length > 0) out.push(new Op(this.#held(handle).path, { kind: "drop", runs }));
    }
    return out.sort((a, b) => Field.#compare(a.path, b.path));
  }

  /** Paths as Rust orders `Vec<Step>`: step by step, a key before an item. */
  static #compare(this: void, a: Path, b: Path): number {
    for (let at = 0; at < Math.min(a.length, b.length); at++) {
      const [left, right] = [a[at], b[at]];
      if (left === undefined || right === undefined) break;
      const order =
        "key" in left
          ? "key" in right
            ? Values.compare(left.key, right.key)
            : -1
          : "key" in right
            ? 1
            : Id.compare(left.item, right.item);
      if (order !== 0) return order;
    }
    return a.length - b.length;
  }

  /**
   * The offsets of `run` taken out at or below `bound`: all of a run retracted by then, else those
   * its delete reached by then, which its slope makes a prefix or a suffix.
   */
  static #taken(this: void, run: Run, bound: number): readonly [number, number] | undefined {
    if (run.retracted !== undefined && run.retracted.seq <= bound) return [0, run.len];
    const deleted = run.deleted;
    if (deleted === undefined) return undefined;
    const reach = (offset: number): number => Math.min(Math.max(offset, 0), run.len);
    const [from, to] =
      run.slope === 0
        ? [0, deleted.seq <= bound ? run.len : 0]
        : run.slope > 0
          ? [0, reach(bound + 1 - deleted.seq)]
          : [reach(deleted.seq - bound), run.len];
    return to > from ? [from, to] : undefined;
  }

  /**
   * Every override the sequence containers hold, as its writer and the floor it was placed on, and
   * the writer of every own-authored-delete mark.
   */
  frames(): readonly [(readonly [Writer, number])[], Writer[]] {
    this.#indexed();
    const overrides: (readonly [Writer, number])[] = [];
    const marks: Writer[] = [];
    for (const handle of this.#history.keys()) {
      const body = this.#held(handle).body;
      const held =
        body.kind === "text" ? [body.text] : body.kind === "list" ? body.list.history() : [];
      for (const sibling of held) {
        for (const override of sibling.overrides) overrides.push([override.writer, override.pin]);
        for (const mark of sibling.marks) marks.push(mark.writer);
      }
    }
    return [overrides, marks];
  }

  /** The placements and scalars every sequence container holds that no longer render. */
  tombstones(): number {
    this.#indexed();
    let out = 0;
    for (const handle of this.#history.keys())
      for (const order of this.#orders(handle)) out += order.total - order.visible;
    return out;
  }

  /**
   * The writers whose overrides, own-authored-delete marks or own runs (`Order.own`) a sequence
   * container the field holds restored holds.
   */
  holders(): Writer[] {
    this.#indexed();
    const out: Writer[] = [];
    for (const held of this.#holding.values()) if (!held.handles.empty) out.push(held.writer);
    return out;
  }

  /**
   * Clear `writer`'s overrides, own-authored-delete marks and own runs its pin `pin` has reached,
   * in every sequence container.
   */
  expire(writer: Writer, pin: number): number {
    this.#indexed();
    let gone = 0;
    const holding = this.#holding.get(writer.hex)?.handles;
    for (const handle of holding?.keys() ?? []) {
      const body = this.#held(handle).body;
      let held = false;
      if (body.kind === "text")
        held =
          (body.text.overrides.of(writer)[0]?.placed.seq ?? Number.POSITIVE_INFINITY) <= pin ||
          (body.text.marks.of(writer)[0]?.seq ?? Number.POSITIVE_INFINITY) <= pin ||
          (body.text.order.own.of(writer)[0]?.seq ?? Number.POSITIVE_INFINITY) <= pin;
      else held = body.kind === "list";
      let here = 0;
      let keeps = false;
      if (held) {
        const own = this.#node(handle).body;
        if (own.kind === "text") here = own.text.expire(writer, pin);
        else if (own.kind === "list") here = own.list.expire(writer, pin);
      }
      const after = this.#held(handle).body;
      if (after.kind === "text")
        keeps =
          after.text.overrides.of(writer).length > 0 ||
          after.text.marks.of(writer).length > 0 ||
          after.text.order.own.of(writer).length > 0;
      else if (after.kind === "list") keeps = after.list.keeps(writer);
      if (here > 0) this.#save(handle);
      if (!keeps) holding?.unfile(handle, handle);
      gone += here;
    }
    return gone;
  }

  /**
   * A reclaim ({@link AliasesLaw}): the fresh writer `to` takes `from`'s frame in every
   * container, once: the field keeps the reclaims it took (`lists`), so it takes none again.
   */
  reclaim(from: Writer, to: Writer): void {
    if (this.#reclaims.of(from).equals(this.#reclaims.of(to))) return;
    this.#every();
    for (let handle = 0; handle < this.#nodes.length; handle++) {
      const body = this.#held(handle).body;
      if (body.kind === "list" && body.list.paged) this.page(Miss.every(body.list.container));
    }
    for (let handle = 0; handle < this.#nodes.length; handle++) {
      const kind = this.#held(handle).body.kind;
      if (kind !== "text" && kind !== "list") continue;
      const node = this.#node(handle);
      const own = node.body;
      if (own.kind === "text") own.text.reclaim(from, to);
      else if (own.kind === "list") own.list.reclaim(from, to);
      this.#save(handle);
    }
    this.#reclaims = this.#reclaims.add(from, to);
    const moved = this.#holding.get(from.hex);
    if (moved === undefined) return;
    this.#holding.delete(from.hex);
    let held = this.#holding.get(to.hex);
    if (held === undefined)
      this.#holding.set(to.hex, (held = { writer: to, handles: new Starts() }));
    for (const handle of moved.handles.keys()) held.handles.set(handle, 1);
  }

  /**
   * A container's directory key: its path's steps, `0x00 lp(key) | 0x01 item`, with no count
   * before them, so a container's entry sorts right before its descendants' and its sibling
   * lists', and a list's new item files beside the entries it changes.
   */
  static #entry(this: void, out: Bytes, path: Path): void {
    for (const step of path) {
      if ("key" in step) {
        out.byte(0);
        out.str(step.key);
      } else {
        out.byte(1);
        out.raw(step.item.bytes);
      }
    }
  }

  /** The path a directory key names, up to the end, a sibling list's `0x02` or a run's `0x03`. */
  static #unkeyed(this: void, key: Reader): Path {
    const path: Path[number][] = [];
    while (!key.done && (key.rest[0] ?? SIBLING) < SIBLING)
      path.push(key.tag(2) === 0 ? { key: key.str() } : { item: Codec.readId(key) });
    return path;
  }

  /** A sibling list's directory key: its list's key, then `0x02 ‖ opt(parent)`. */
  static #sibling(this: void, path: Path, parent: Id | undefined): Uint8Array {
    return Bytes.encode((out) => {
      Field.#entry(out, path);
      out.byte(SIBLING);
      Codec.optId(out, parent);
    });
  }

  /** A tree's run of placement keys' directory key: its list's key, then `0x03 ‖ first`. */
  static #run(this: void, path: Path, first: Id): Uint8Array {
    return Bytes.encode((out) => {
      Field.#entry(out, path);
      out.byte(RUN);
      out.raw(first.bytes);
    });
  }

  /** The directory key of the container at `path`. */
  static entry(this: void, path: Path): Uint8Array {
    return Bytes.encode((out) => Field.#entry(out, path));
  }

  /** The directory keys of the sibling list a placement under `parent` fills and of its run. */
  static filed(this: void, path: Path, parent: Id | undefined, first: Id): Uint8Array[] {
    return [Field.#sibling(path, parent), Field.#run(path, first)];
  }

  /** The run of placement keys a run's entry files: its first, read off its key, its length and its list. */
  static #runOf(this: void, key: Reader, data: Uint8Array): Keyed {
    if (data[0] !== RUN_ENTRY) return invariant("a run's entry of no run");
    if (key.byte() !== RUN) return invariant("a run's entry keyed by no list");
    const first = Codec.readId(key);
    key.finish();
    const tops = new Reader(data.subarray(1));
    const len = tops.u32();
    const parent = Codec.readOptId(tops);
    tops.finish();
    return { first, len, parent };
  }

  /**
   * Set the directory's entry `key` to `data`, one filed `once` only when it holds none, and
   * delete it for no data.
   */
  #file(key: Uint8Array, data: Uint8Array | undefined, once: boolean): void {
    const [at, held] = find(this.#directory, key, whole);
    if (once && held) return;
    if (data === undefined) {
      if (held) this.#directory.replace(at, at + 1, []);
      return;
    }
    this.#directory.replace(at, at + (held ? 1 : 0), [new Row(key, 1, key, data)]);
  }

  /**
   * Write every container's pages changed since, its stale slots rebuilt first, and file each
   * one's tops in the directory: the field's tops, `opt(directory item) u32(next)`. A directory
   * entry is `0x00 ‖ kind ‖ tops` for a container (a text's roots and pages; a map's or set's
   * `0x01 ‖ opt(digest) ‖ leaves` or `0x00 ‖ roots`; a count's `f64`; a cell's `opt(value)`;
   * nothing for a list), keyed by its path, and `0x01 ‖ roots ‖ pages` for a list's or tree's
   * sibling list, keyed by its list's path, `0x02` and its parent node. A container's or sibling
   * list's trees are its entry's while their level-0 pages hold at most `BUDGET` bytes, a map's or
   * set's as its leaves (`View.writeLeaves`), a text's or sibling list's as pages
   * (`Inline.persist`), and rows at the store's version past it, so the directory's rows pack small
   * containers as they pack its entries.
   */
  persist(nodes: Nodes, hashes: Hashes): Uint8Array {
    this.stage(nodes, hashes);
    for (const [key, data, once] of this.#staged) this.#file(key, data, once);
    this.#staged = [];
    const top = this.#directory.persist(nodes, hashes);
    return Bytes.encode((out) => {
      Codec.option(out, top, (held) => held.write(out));
      out.u32(this.#next);
    });
  }

  /**
   * The containers' part of `persist`: their pages written and the entries naming them staged for
   * the directory, which the next `persist` files and writes. A persist runs again for each
   * directory page its rows bring in unloaded, and a field staged apart runs only the directory's
   * part again, its containers hashed and written once.
   */
  stage(nodes: Nodes, hashes: Hashes): void {
    this.root(hashes);
    const entries = this.#staged;
    const lazy = this.#lazy;
    const next = { next: Math.max(this.#next, lazy?.next ?? 0) };
    const view = (item: Item | undefined): Uint8Array =>
      encodeRoots({
        order: undefined,
        view: item,
        marks: undefined,
        starts: undefined,
        aliases: Aliases.empty,
        own: new Held(OWN),
      });
    const changed = this.#changed.keys();
    this.#changed = new Starts();
    for (const handle of changed) {
      if (!this.#held(handle).unsaved) continue;
      const node = this.#node(handle);
      node.unsaved = false;
      const body = node.body;
      const data = Bytes.encode((out) => {
        out.byte(CONTAINER);
        out.byte(Schema.tag(node.kind));
        const paged = (trees: View): void => {
          if (trees.content(BUDGET) <= BUDGET) {
            trees.forget(node.inline ? undefined : nodes);
            node.inline = true;
            out.byte(LEAVES);
            trees.writeLeaves(out, hashes);
            return;
          }
          if (node.inline) trees.forget(undefined);
          node.inline = false;
          if (trees.container === UNWRITTEN) {
            trees.container = next.next;
            next.next += 1;
          }
          out.byte(ROWS);
          out.raw(view(trees.persist(nodes, hashes)));
        };
        switch (body.kind) {
          case "text": {
            const text = body.text;
            const [roots, inline] = Inline.persist(nodes, node.inline, text, (into) =>
              text.persist(into, hashes),
            );
            node.inline = inline !== undefined;
            out.raw(encodeRoots(roots));
            Inline.write(out, inline);
            break;
          }
          case "list": {
            for (const [parent, roots, inline] of body.list.persist(nodes, hashes, next))
              entries.push([
                Field.#sibling(node.path, parent),
                Bytes.encode((tops) => {
                  tops.byte(SIBLING_ENTRY);
                  tops.raw(encodeRoots(roots));
                  Inline.write(tops, inline);
                }),
                false,
              ]);
            const [runs, retired] = body.list.entries();
            for (const run of runs)
              entries.push([
                Field.#run(node.path, run.first),
                Bytes.encode((tops) => {
                  tops.byte(RUN_ENTRY);
                  tops.u32(run.len);
                  Codec.optId(tops, run.parent);
                }),
                false,
              ]);
            for (const first of retired)
              entries.push([Field.#run(node.path, first), undefined, false]);
            break;
          }
          case "map":
            paged(body.map.view);
            break;
          case "set":
            paged(body.set.view);
            break;
          case "count":
            out.f64(body.count);
            if (body.claim > 0) out.u64(BigInt(body.claim));
            break;
          case "cell":
            Codec.optValue(out, body.cell);
            if (body.claim > 0) out.u64(BigInt(body.claim));
            break;
        }
      });
      // A list's entry is its kind alone, which never changes once filed.
      entries.push([
        Bytes.encode((out) => Field.#entry(out, node.path)),
        data,
        body.kind === "list",
      ]);
    }
    this.#next = next.next;
    if (lazy !== undefined) lazy.next = Math.max(lazy.next, next.next);
  }

  /** The key of the directory's top page a field's tops name: none while the directory is inline. */
  static directory(this: void, held: Uint8Array): PageKey | undefined {
    const reader = new Reader(held);
    const top = Codec.readOption(reader, () => Item.read(reader));
    reader.u32();
    reader.finish();
    return top?.node.kind === "page" ? top.node.key : undefined;
  }

  /**
   * The roots of every container and sibling list a field's tops name whose pages are rows of
   * their own, read off its directory, whose pages `nodes` holds: what a reader fetches, a level
   * at a time, before `open`, and what a snapshot pages.
   */
  static roots(this: void, nodes: Nodes, held: Uint8Array): Roots[] {
    const reader = new Reader(held);
    const top = Codec.readOption(reader, () => Item.read(reader));
    reader.u32();
    reader.finish();
    return opened(0, nodes, top, "directory")
      .all()
      .flatMap((entry) => Field.named(entry.data) ?? []);
  }

  /**
   * The roots of the container or sibling list one directory entry names, when its pages are rows
   * of their own.
   */
  static named(this: void, data: Uint8Array | undefined): Roots | undefined {
    if (data === undefined) return invariant("a directory entry with no tops");
    if (data[0] === CONTAINER && Field.#viewed(data[1]))
      return data[2] === ROWS ? decodeRoots(data.subarray(3)) : undefined;
    let tops: Reader | undefined;
    if (data[0] === SIBLING_ENTRY) tops = new Reader(data.subarray(1));
    else if (data[0] === CONTAINER && Field.#text(data[1])) tops = new Reader(data.subarray(2));
    if (tops === undefined) return undefined;
    const roots = readRoots(tops);
    return Inline.holds(tops) ? undefined : roots;
  }

  /** Whether a container of kind tag `tag` is a text, whose entry holds its roots and pages. */
  static #text(this: void, tag: number | undefined): boolean {
    return tag === Schema.tag({ kind: "text" }) || tag === Schema.tag({ kind: "rich" });
  }

  /** Whether a container of kind tag `tag` is a map or a set, whose entry holds rows' tops or leaves. */
  static #viewed(this: void, tag: number | undefined): boolean {
    return tag === Schema.tag({ kind: "map", fields: [] }) || tag === Schema.tag({ kind: "set" });
  }

  /**
   * The field of `kind` its tops name, read whole from its pages: every container its directory
   * holds, made under its path, then every sibling list into its list.
   */
  static open(this: void, kind: Kind, nodes: Nodes, held: Uint8Array): Field {
    const reader = new Reader(held);
    const top = Codec.readOption(reader, () => Item.read(reader));
    const next = reader.u32();
    reader.finish();
    const field = new Field(kind, false);
    field.#next = next;
    field.#directory = opened(0, nodes, top, "directory");
    const siblings: (readonly [Path, Id | undefined, Roots, Inline | undefined])[] = [];
    const runs: (readonly [Path, Keyed])[] = [];
    for (const entry of field.#directory.all()) {
      const data = entry.data;
      if (data === undefined) return invariant("a directory entry with no tops");
      const key = new Reader(entry.key);
      const path = Field.#unkeyed(key);
      if (data[0] === CONTAINER) {
        key.finish();
        field.#restore(nodes, path, entry.key, data.subarray(1));
      } else if (data[0] === RUN_ENTRY) runs.push([path, Field.#runOf(key, data)]);
      else siblings.push([path, ...Field.#entryTops(key, data)]);
    }
    const cursor = { next: field.#next };
    for (const [path, parent, roots, inline] of siblings) {
      const body = field.#nodes.get(field.#handle(path)).body;
      if (body.kind !== "list") return invariant("a sibling entry of no list");
      body.list.restore(parent, nodes, [roots, inline], cursor);
    }
    for (const [path, run] of runs) {
      const body = field.#nodes.get(field.#handle(path)).body;
      if (body.kind !== "list") return invariant("a run's entry of no list");
      body.list.keyed(run.first, run.len, run.parent);
    }
    field.#next = cursor.next;
    for (let handle = 0; handle < field.#nodes.length; handle++) field.#index(handle);
    field.root(new Hashes());
    for (let handle = 0; handle < field.#nodes.length; handle++)
      field.#held(handle).owner = PRISTINE;
    return field;
  }

  /**
   * The field of `kind` its tops name, read in part: its directory opened from its top, and each
   * container restored off its entry as a step first reaches it, its trees read only where a walk
   * steps (`Order.open`, `View.open`), each page they lack a load signal (`load`), `locator`
   * placing the ids no loaded order leaf holds; a tree's lists, a rich text's trees and a plain
   * list's view are read whole. Each history container's overrides and marks are the ones `lists`
   * holds (`lists`), never read off its runs. It reads nothing `nodes` does not hold already.
   */
  static lazy(
    this: void,
    kind: Kind,
    nodes: Nodes,
    held: Uint8Array,
    lists: Uint8Array,
    locator: Locator | undefined,
  ): Field {
    const reader = new Reader(held);
    const top = Codec.readOption(reader, () => Item.read(reader));
    const next = reader.u32();
    reader.finish();
    const field = new Field(kind, false);
    field.#next = next;
    field.#directory = View.open(0, top, "directory");
    const directory = top?.node.kind === "page" ? top.node.key : undefined;
    Pages.held(nodes, directory === undefined ? [] : [directory], (page, key) =>
      field.#directory.load(Pages.view(page), key),
    );
    const listed = new Map<string, Map<number, Lists>>();
    const siblings = new Map<string, (Id | undefined)[]>();
    const read = new Reader(lists);
    field.#reclaims = Aliases.read(read);
    for (let count = read.count(); count > 0; count--) {
      const bytes = read.bytes();
      const key = new Reader(bytes);
      const path = Field.#unkeyed(key);
      if (!key.done && key.byte() === SIBLING) {
        const tree = named(Bytes.encode((out) => Field.#entry(out, path)));
        siblings.set(tree, [...(siblings.get(tree) ?? []), Codec.readOptId(key)]);
      }
      const held = new Map<number, Lists>();
      for (let each = read.count(); each > 0; each--) held.set(read.u32(), Text.readLists(read));
      listed.set(named(bytes), held);
    }
    read.finish();
    field.#lazy = {
      nodes,
      locator,
      directory,
      listed,
      siblings,
      trees: new Map(),
      versioned: new Map(),
      restored: new Map(),
      opened: new Map(),
      next,
    };
    return field;
  }

  /**
   * What a store keeps beside the field's tops for `lazy`: its reclaims, then every history
   * container's sequences' overrides and own-authored-delete marks by their order's page container,
   * by its directory key: `aliases count (lp(key) count (u32(container) lists)*)*`. A settled
   * container is not named, so the next write's pass over history never restores it ({@link History}).
   */
  lists(): Uint8Array {
    this.#indexed();
    const entries: (readonly [Uint8Array, readonly Sibling[] | Text])[] = [];
    for (const handle of this.#history.keys()) {
      if (this.#settled(handle)) continue;
      const node = this.#held(handle);
      const body = node.body;
      const key = Bytes.encode((out) => Field.#entry(out, node.path));
      if (body.kind === "text") entries.push([key, body.text]);
      else if (body.kind === "list" && body.list.tree)
        for (const sibling of body.list.history())
          entries.push([Field.#sibling(node.path, sibling.parent), [sibling]]);
      else if (body.kind === "list") entries.push([key, body.list.siblings()]);
    }
    return Bytes.encode((out) => {
      this.#reclaims.write(out);
      out.count(entries.length);
      for (const [key, held] of entries) {
        out.bytes(key);
        const each = held instanceof Text ? [held] : held;
        out.count(each.length);
        for (const sequence of each) {
          out.u32(sequence.order.container);
          Text.writeLists(out, [[...sequence.overrides], [...sequence.marks]]);
        }
      }
    });
  }

  /** Fill the unloaded page at `key`'s position, of the directory or of the container it names. */
  load(page: Page, key: PageKey): void {
    if (key.position.tree === "directory") {
      this.#directory.load(Pages.view(page), key);
      return;
    }
    const body = this.#opened(key.position.container);
    if (body?.kind === "text") body.text.load(page, key);
    else if (body?.kind === "list") body.list.load(page, key);
    else if (body?.kind === "map") body.map.view.load(Pages.view(page), key);
    else if (body?.kind === "set") body.set.view.load(Pages.view(page), key);
  }

  /** Whether the directory or the container a position names holds its page loaded. */
  knows(position: Position): boolean {
    if (position.tree === "directory") return this.#directory.knows(position);
    const body = this.#opened(position.container);
    if (body?.kind === "text") return body.text.knows(position);
    if (body?.kind === "list") return body.list.knows(position);
    if (body?.kind === "map") return body.map.view.knows(position);
    if (body?.kind === "set") return body.set.view.knows(position);
    return false;
  }

  /**
   * The container whose trees read pages under page container `container`: the one this field
   * holds at its path, its own copy once a change made one, else the version's every clone
   * restores. A load fills the trees the field's work reads, never a copy it no longer reads.
   */
  #opened(container: number): Container | undefined {
    const lazy = this.#lazy;
    const path = lazy?.opened.get(container);
    if (lazy === undefined || path === undefined) return undefined;
    let at = this.#nodes.length === 0 ? undefined : 0;
    for (const step of path) at = at === undefined ? undefined : this.#child(at, step);
    if (at !== undefined) return this.#held(at).body;
    return lazy.restored.get(named(Bytes.encode((out) => Field.#entry(out, path))))?.body;
  }

  /**
   * File sequence container `handle` when it holds history, and each writer whose overrides or
   * own-authored-delete marks it holds.
   */
  #index(handle: number): void {
    const body = this.#held(handle).body;
    if (body.kind !== "text" && body.kind !== "list") return;
    if (!this.#settled(handle)) this.#history.set(handle, 1);
    const writers =
      body.kind === "text"
        ? [
            ...body.text.overrides.writers(),
            ...body.text.marks.writers(),
            ...body.text.order.own.writers(),
          ]
        : body.list.holders();
    for (const writer of writers) this.#hold(handle, writer);
  }

  /**
   * Restore every container the version's lists name, before a pass over the containers that hold
   * history (`frames`, `tombstones`, `drops`, `expire`, `purge`, `lists`): no other holds any.
   */
  #indexed(): void {
    const lazy = this.#lazy;
    if (lazy === undefined || this.#listed) return;
    for (const name of lazy.listed.keys())
      this.#handle(Field.#unkeyed(new Reader(Uint8Array.from(name, (at) => at.charCodeAt(0)))));
    this.#listed = true;
  }

  /**
   * Restore paged tree `list`'s sibling list under `parent` off its directory entry at `path`, with
   * the overrides and marks `lists` names for it, or know the directory holds none: what it
   * restored, as the version holds it.
   */
  #sibled(
    nodes: Nodes,
    list: List,
    path: Path,
    parent: Id | undefined,
    cursor: { next: number },
  ): Sibling | null {
    const lazy = this.#lazy;
    if (lazy === undefined) return invariant("a paged tree in a field read whole");
    const key = Field.#sibling(path, parent);
    const data = this.#filed(key);
    if (data === undefined) {
      list.missing(parent);
      return null;
    }
    const reader = new Reader(key);
    Field.#unkeyed(reader);
    const [, roots, held] = Field.#entryTops(reader, data);
    const lists = lazy.listed.get(named(key))?.get(written(roots) ?? UNWRITTEN) ?? UNLISTED;
    list.restore(parent, nodes, [roots, held], cursor, lists, lazy.locator);
    return list.restored(parent) ?? invariant("a sibling list its restore did not hold");
  }

  /**
   * Read what `miss` names into its paged tree from the directory ({@link Paged}): the sibling list
   * under a node, restored at its tops; the run of keys filed at or before a placement; or every
   * sibling list and run, which leaves the tree read whole. A directory page it lacks is a load
   * signal, and what it read before one stays read.
   */
  page(miss: Miss): void {
    const lazy = this.#lazy;
    const path = lazy?.trees.get(miss.container);
    if (lazy === undefined || path === undefined) return invariant("a miss of no paged tree");
    const node = this.#node(this.#handle(path));
    const body = node.body;
    if (body.kind !== "list") return invariant("a paged tree that is no list");
    const list = body.list;
    if (list.answered(miss)) return;
    const cursor = { next: Math.max(this.#next, lazy.next) };
    const restore = (parent: Id | undefined): void => {
      const name = named(Field.#sibling(path, parent));
      const made = this.#sibled(lazy.nodes, list, path, parent, cursor);
      if (made !== null) lazy.opened.set(made.order.container, path);
      if (!lazy.versioned.has(name)) lazy.versioned.set(name, made?.copy(PRISTINE) ?? null);
    };
    if (miss.kind === "list") restore(miss.parent);
    else if (miss.kind === "placement" && miss.key !== undefined) {
      const prefix = Bytes.encode((out) => {
        Field.#entry(out, path);
        out.byte(RUN);
      });
      const [at, held] = find(this.#directory, Field.#run(path, miss.key), whole);
      const leaves: Leaf[] = [];
      const index = held ? at : at - 1;
      if (index >= 0) this.#directory.span(index, index + 1, leaves);
      const leaf = leaves[0];
      let run: Keyed | undefined;
      if (leaf !== undefined && prefix.every((byte, offset) => leaf.key[offset] === byte)) {
        const reader = new Reader(leaf.key);
        Field.#unkeyed(reader);
        run = Field.#runOf(reader, leaf.data ?? invariant("a directory entry with no tops"));
      }
      list.found(miss.key, run);
    } else if (miss.kind === "every") {
      for (const [parent] of this.#siblings(path, true))
        if (list.restored(parent) === undefined) restore(parent);
      for (const run of this.#runs(path)) list.keyed(run.first, run.len, run.parent);
      list.unpage();
    }
    this.#next = Math.max(this.#next, cursor.next);
    lazy.next = Math.max(lazy.next, cursor.next);
  }

  /**
   * The signals the retraction walks `miss` names (`Miss.walks`) raise in its paged tree, each
   * walk's first: none once every walk reads only what the tree holds.
   */
  walk(miss: Miss): EmbeddedUnloadedError[] {
    const path = this.#lazy?.trees.get(miss.container);
    if (path === undefined || miss.walks.length === 0) return [];
    const body = this.#held(this.#handle(path)).body;
    if (body.kind !== "list") return invariant("a paged tree that is no list");
    return body.list.walk(miss.walks);
  }

  /**
   * The directory pages the reads `misses` name step into unloaded, so a reader loads them
   * together, a level a round, before `page` reads each.
   */
  unread(misses: readonly Miss[]): PageKey[] {
    const lazy = this.#lazy;
    if (lazy === undefined) return [];
    const keys: Uint8Array[] = [];
    for (const miss of misses) {
      const path = lazy.trees.get(miss.container);
      if (path === undefined) continue;
      if (miss.kind === "list") keys.push(Field.#sibling(path, miss.parent));
      else if (miss.kind === "placement" && miss.key !== undefined)
        keys.push(Field.#run(path, miss.key));
    }
    return this.#directory.unloaded(
      keys.map((sought) => (key: Uint8Array) => Values.bytes(key, sought) < 0),
    );
  }

  /** Restore every container the directory names, its pages read whole first. */
  #every(): void {
    const lazy = this.#lazy;
    if (lazy === undefined) return;
    const keys = lazy.directory === undefined ? [] : [lazy.directory];
    Pages.walk(lazy.nodes, keys, (page, key) => this.#directory.load(Pages.view(page), key));
    for (const entry of this.#directory.all())
      if (entry.data?.[0] === CONTAINER) this.#handle(Field.#unkeyed(new Reader(entry.key)));
  }

  /** The container at `path` its directory entry names, restored, when the field reads in part. */
  #restored(path: Path): number | undefined {
    const lazy = this.#lazy;
    const kind = Schema.at(this.kind, path);
    if (lazy === undefined || kind === undefined || kind.kind === "value") return undefined;
    const key = Bytes.encode((out) => Field.#entry(out, path));
    const data = this.#filed(key);
    if (data === undefined) return undefined;
    if (data[0] !== CONTAINER) return invariant("a container's entry of no container");
    return this.#restore(lazy.nodes, path, key, data.subarray(1));
  }

  /** The data of the directory's entry `key`, when it holds one. */
  #filed(key: Uint8Array): Uint8Array | undefined {
    const [at, held] = find(this.#directory, key, whole);
    if (!held) return undefined;
    const out: Leaf[] = [];
    this.#directory.span(at, at + 1, out);
    return out[0]?.data ?? invariant("a directory entry with no tops");
  }

  /** A sibling list's entry: its parent, read off its key past its list's path, and its tops. */
  static #entryTops(
    this: void,
    key: Reader,
    data: Uint8Array,
  ): readonly [Id | undefined, Roots, Inline | undefined] {
    if (data[0] !== SIBLING_ENTRY) return invariant("a directory entry of no kind");
    if (key.byte() !== SIBLING) return invariant("a sibling entry keyed by no list");
    const parent = Codec.readOptId(key);
    key.finish();
    const tops = new Reader(data.subarray(1));
    const roots = readRoots(tops);
    const inline = Inline.read(tops);
    tops.finish();
    return [parent, roots, inline];
  }

  /**
   * The sibling lists list `path` files: a list's one, or every one of a tree, whose entries are
   * the directory's keys past the list's path and `0x02`.
   */
  #siblings(path: Path, tree: boolean): (readonly [Id | undefined, Roots, Inline | undefined])[] {
    const out: (readonly [Id | undefined, Roots, Inline | undefined])[] = [];
    const entry = (key: Uint8Array, data: Uint8Array): void => {
      const reader = new Reader(key);
      Field.#unkeyed(reader);
      out.push(Field.#entryTops(reader, data));
    };
    if (!tree) {
      const key = Field.#sibling(path, undefined);
      const data = this.#filed(key);
      if (data !== undefined) entry(key, data);
      return out;
    }
    const prefix = Bytes.encode((key) => {
      Field.#entry(key, path);
      key.byte(SIBLING);
    });
    const directory = this.#directory;
    for (let [at] = find(directory, prefix, whole); at < directory.leaves; at++) {
      const leaves: Leaf[] = [];
      directory.span(at, at + 1, leaves);
      const leaf = leaves[0];
      if (leaf === undefined || !prefix.every((byte, index) => leaf.key[index] === byte)) break;
      entry(leaf.key, leaf.data ?? invariant("a directory entry with no tops"));
    }
    return out;
  }

  /** The runs of placement keys tree `path` files: the directory's entries past its path and `0x03`. */
  #runs(path: Path): Keyed[] {
    const prefix = Bytes.encode((key) => {
      Field.#entry(key, path);
      key.byte(RUN);
    });
    const out: Keyed[] = [];
    const directory = this.#directory;
    for (let [at] = find(directory, prefix, whole); at < directory.leaves; at++) {
      const leaves: Leaf[] = [];
      directory.span(at, at + 1, leaves);
      const leaf = leaves[0];
      if (leaf === undefined || !prefix.every((byte, index) => leaf.key[index] === byte)) break;
      const key = new Reader(leaf.key);
      Field.#unkeyed(key);
      out.push(Field.#runOf(key, leaf.data ?? invariant("a directory entry with no tops")));
    }
    return out;
  }

  /**
   * A container a directory entry names, `kind ‖ tops` (`data`), at `path` under the container its
   * path's prefix names: whole when the field is read whole, the directory's order (shorter paths
   * first) having made its parent already; else made once for every clone (`Lazy.restored`), a
   * list's sibling lists with it, its root its tops'.
   */
  #restore(nodes: Nodes, path: Path, key: Uint8Array, data: Uint8Array): number {
    const kind = Schema.at(this.kind, path);
    if (kind === undefined) return invariant("a directory entry the schema does not hold");
    if (data[0] === undefined) return invariant("a directory entry with no kind");
    if (data[0] !== Schema.tag(kind)) return invariant("a directory entry of another kind");
    const step = path[path.length - 1];
    const above = step === undefined ? undefined : this.#handle(path.slice(0, -1));
    const lazy = this.#lazy;
    const name = named(key);
    let made = lazy?.restored.get(name);
    if (made === undefined) {
      made = this.#made(nodes, kind, path, data.subarray(1), lazy?.listed.get(name));
      if (lazy !== undefined) {
        lazy.restored.set(name, made);
        for (const container of Field.#containers(made.body)) lazy.opened.set(container, path);
      }
    }
    this.#next = Math.max(this.#next, made.next);
    const handle = this.#nodes.length;
    let parent: readonly [number, Link] | undefined;
    if (step !== undefined && above !== undefined) {
      if ("key" in step) {
        this.#nests(above).set(step.key, handle);
        parent = [above, { key: step.key }];
      } else {
        this.#items.set(step.item, handle);
        parent = [above, { item: step.item }];
      }
    }
    const node = new Node(
      path,
      kind,
      made.body,
      parent,
      undefined,
      lazy === undefined ? this.#owner : PRISTINE,
    );
    node.unsaved = false;
    node.inline = made.inline;
    this.#nodes.push(node);
    if (lazy !== undefined) {
      node.dirty = false;
      node.root = made.root;
      this.#index(handle);
    }
    return handle;
  }

  /** The page containers a container's trees read their pages under. */
  static #containers(this: void, body: Container): number[] {
    switch (body.kind) {
      case "text":
        return [body.text.order.container];
      case "list":
        return body.list.siblings().map((sibling) => sibling.order.container);
      case "map":
        return [body.map.view.container];
      case "set":
        return [body.set.view.container];
      default:
        return [];
    }
  }

  /**
   * The content of a container of `kind` at `path` its entry's tops (`data`) name, and in a field
   * read in part its sibling lists' and its root, its sequences' overrides and marks the ones
   * `listed` holds by their page container. A container its tops write no page under takes one.
   */
  #made(
    nodes: Nodes,
    kind: Kind,
    path: Path,
    data: Uint8Array,
    listed: ReadonlyMap<number, Lists> | undefined,
  ): Restored {
    const lazy = this.#lazy;
    const cursor = { next: Math.max(this.#next, lazy?.next ?? 0) };
    const fresh = (): number => {
      cursor.next += 1;
      return cursor.next - 1;
    };
    let inline: Inline | undefined;
    const paged = (): Roots => {
      const reader = new Reader(data);
      const roots = readRoots(reader);
      inline = Inline.read(reader);
      reader.finish();
      return roots;
    };
    let body: Container;
    switch (kind.kind) {
      case "text":
      case "rich": {
        const roots = paged();
        const container = written(roots) ?? fresh();
        const rich = kind.kind === "rich";
        if (lazy !== undefined && inline === undefined && !rich) {
          const [overrides, marks] = listed?.get(container) ?? UNLISTED;
          const text = Text.open(container, roots, overrides, marks, false, lazy.locator);
          Pages.held(nodes, tops(roots), (page, key) => text.load(page, key));
          body = { kind: "text", text };
          break;
        }
        const text = Text.open(container, roots, [], [], rich);
        Pages.walk(inline ?? nodes, tops(roots), (page, key) => text.load(page, key));
        [text.overrides, text.marks] = Lane.indexed(text.order);
        body = { kind: "text", text };
        break;
      }
      case "list":
      case "tree": {
        const tree = kind.kind === "tree";
        const list = new List(fresh(), tree, kind.kind === "list" && kind.item.kind === "value");
        if (lazy !== undefined && tree) {
          list.page();
          lazy.trees.set(list.container, path);
          const name = named(Bytes.encode((out) => Field.#entry(out, path)));
          for (const parent of [undefined, ...(lazy.siblings.get(name) ?? [])])
            this.#sibled(nodes, list, path, parent, cursor);
        } else if (lazy !== undefined)
          for (const [parent, roots, held] of this.#siblings(path, tree))
            list.restore(
              parent,
              nodes,
              [roots, held],
              cursor,
              listed?.get(written(roots) ?? UNWRITTEN) ?? UNLISTED,
              lazy.locator,
            );
        body = { kind: "list", list };
        break;
      }
      case "map":
        body = {
          kind: "map",
          map: Mapping.open(this.#keyedView(nodes, data), Field.#nested(kind.fields)),
        };
        break;
      case "set":
        body = { kind: "set", set: new Members(this.#keyedView(nodes, data)) };
        break;
      case "count": {
        const reader = new Reader(data);
        const count = reader.f64();
        body = { kind: "count", count, claim: reader.done ? 0 : Number(reader.u64()) };
        break;
      }
      case "cell": {
        const reader = new Reader(data);
        const cell = Codec.readOptValue(reader);
        body = { kind: "cell", cell, claim: reader.done ? 0 : Number(reader.u64()) };
        break;
      }
      case "value":
        return invariant("a directory entry for a plain value");
    }
    if (lazy !== undefined) lazy.next = Math.max(lazy.next, cursor.next);
    return {
      body,
      inline: inline !== undefined,
      root: lazy === undefined ? new Uint8Array(32) : undefined,
      next: cursor.next,
    };
  }

  /**
   * A map's or set's view from its entry: the leaves the entry holds, which take a page container
   * only once they are written as rows, or the tops of its rows.
   */
  #keyedView(nodes: Nodes, data: Uint8Array): View {
    const reader = new Reader(data);
    if (reader.byte() === LEAVES) {
      const view = View.readLeaves(UNWRITTEN, "view", reader);
      reader.finish();
      return view;
    }
    const roots = readRoots(reader);
    reader.finish();
    const container = roots.view?.container();
    if (container === undefined) return invariant("a map's or set's rows with no top");
    if (this.#lazy === undefined) return opened(container, nodes, roots.view);
    const view = View.open(container, roots.view);
    Pages.held(nodes, tops(roots), (page, key) => view.load(Pages.view(page), key));
    return view;
  }

  /** The value the field renders: a whole-value read. */
  value(): Value {
    this.#top();
    return this.#render(0, 0);
  }

  /** The value container `handle` renders, nested `depth` levels down. */
  #render(handle: number, depth: number): Value {
    const node = this.#held(handle);
    const body = node.body;
    const plain = (value: Value): Value => {
      fits(depth, Values.nesting(value));
      return value;
    };
    switch (body.kind) {
      case "text":
        return plain(body.text.value());
      case "list": {
        const list = body.list;
        if (list.plain) {
          const out: Value[] = [];
          list.values(undefined, (value) => out.push(value));
          return plain(out);
        }
        fits(depth, 1);
        if (list.tree) return this.#forest(handle, list, undefined, new Set(), depth + 1);
        return list.items(undefined).map((item) => this.#rendered(handle, item, depth + 1));
      }
      case "map": {
        fits(depth, 1);
        const out: { [key: string]: Value } = {};
        for (const [key, value] of body.map.plain) {
          fits(depth + 1, Values.nesting(value));
          out[key] = value;
        }
        for (const [key, at] of this.#keys(handle)) {
          const nested = this.#held(at).body;
          if (nested.kind === "cell" && nested.cell === undefined) continue;
          out[key] = this.#render(at, depth + 1);
        }
        return out;
      }
      case "set":
        return plain(body.set.members());
      case "count":
        return body.count;
      case "cell":
        return plain(body.cell ?? null);
    }
  }

  /** A list item or tree node as it renders at `depth`: its map and its `_id`. */
  #rendered(handle: number, item: Id, depth: number): Value {
    const at = this.#item(handle, item);
    if (at === undefined) return invariant("an item with no container");
    const value = this.#render(at, depth);
    if (isObject(value)) value._id = item.text;
    return value;
  }

  /**
   * The nodes list `parent` renders at `depth`, each with its children: a walk that visits each
   * node once, so a cycle a view holds still ends.
   */
  #forest(
    handle: number,
    list: List,
    parent: Id | undefined,
    seen: Set<string>,
    depth: number,
  ): Value[] {
    const out: Value[] = [];
    for (const item of list.items(parent)) {
      if (seen.has(item.key)) continue;
      seen.add(item.key);
      const node = this.#rendered(handle, item, depth);
      fits(depth + 1, 1);
      const children = this.#forest(handle, list, item, seen, depth + 2);
      if (isObject(node)) node.children = children;
      out.push(node);
    }
    return out;
  }

  /**
   * The field's value as its rendered copy holds it ({@link Json}): its Convex JSON, a
   * map's members in its keys' order, each list item's `_id` after its map's members and each tree
   * node's `children` after that, so a member's place is its key's or its item's rank.
   */
  json(): string {
    this.#top();
    return this.#json(0, 0);
  }

  #json(handle: number, depth: number): string {
    const body = this.#held(handle).body;
    switch (body.kind) {
      case "text":
        return encoded(depth, body.text.value());
      case "list": {
        fits(depth, 1);
        const list = body.list;
        if (list.tree) return this.#forestJson(handle, list, undefined, new Set(), depth + 1);
        const items = list.leaves(undefined);
        return `[${items.map((leaf) => this.#itemJson(handle, list, leaf, depth + 1, undefined)).join(",")}]`;
      }
      case "map":
        return `{${this.#members(handle, depth).join(",")}}`;
      case "set":
        return encoded(depth, body.set.members());
      case "count":
        return encoded(depth, body.count);
      case "cell":
        return encoded(depth, body.cell ?? null);
    }
  }

  /** A map's members, `"key":value`, in its keys' order. */
  #members(handle: number, depth: number): string[] {
    const body = this.#held(handle).body;
    if (body.kind !== "map") return invariant("the members of a container that is no map");
    fits(depth, 1);
    const out: string[] = [];
    for (const leaf of body.map.view.all()) {
      const member = this.#member(handle, leaf, depth);
      if (member !== undefined) out.push(member);
    }
    return out;
  }

  /** A map leaf as its member: none for a cell no write assigned or a slot a fold unset. */
  #member(handle: number, leaf: Leaf, depth: number): string | undefined {
    const [key, value] = Mapping.entry(leaf);
    const at = this.#key(handle, key);
    let json: string;
    if (at !== undefined) {
      const nested = this.#held(at).body;
      if (nested.kind === "cell" && nested.cell === undefined) return undefined;
      json = this.#json(at, depth + 1);
    } else if (value === undefined) return undefined;
    else json = encoded(depth + 1, value);
    return `${JSON.stringify(key)}:${json}`;
  }

  /** A list item or tree node as it renders at `depth`: its map's members, `_id`, `children`. */
  #itemJson(
    handle: number,
    list: List,
    leaf: Leaf,
    depth: number,
    seen: Set<string> | undefined,
  ): string {
    const item = Id.decode(leaf.key);
    if (item === undefined) return invariant("a list leaf keyed by no id");
    if (list.plain)
      return encoded(depth, leaf.data === undefined ? null : Values.decode(leaf.data));
    const at = this.#item(handle, item);
    if (at === undefined) return invariant("an item with no container");
    if (this.#held(at).body.kind !== "map") return this.#json(at, depth);
    const members = this.#members(at, depth);
    members.push(`"_id":${JSON.stringify(item.text)}`);
    if (list.tree) {
      fits(depth + 1, 1);
      const children = this.#forestJson(handle, list, item, seen ?? new Set([item.key]), depth + 2);
      members.push(`"children":${children}`);
    }
    return `{${members.join(",")}}`;
  }

  /** The nodes list `parent` holds, each once, as `#forest` renders them. */
  #forestJson(
    handle: number,
    list: List,
    parent: Id | undefined,
    seen: Set<string>,
    depth: number,
  ): string {
    const out: string[] = [];
    for (const leaf of list.leaves(parent)) {
      const item = Id.decode(leaf.key);
      if (item === undefined || seen.has(item.key)) continue;
      seen.add(item.key);
      out.push(this.#itemJson(handle, list, leaf, depth, seen));
    }
    return `[${out.join(",")}]`;
  }

  /**
   * The edits that take the rendered JSON (`json`) of the version the field was opened from to
   * this field's, each in the version's members (`Spliced`). A container no change reached is the
   * version's node and is passed over, and a changed one's members are read off its views' changed
   * pages against the version's (`View.changes`): the edits cost what changed and a logarithmic
   * path. Neighbouring stretches of one container's members are one edit, so no two edits meet.
   * `since`, a clone taken earlier, stands for the version where it loaded the container.
   */
  edits(since?: Field): Spliced[] {
    this.root(new Hashes());
    const edits: Spliced[] = [];
    this.#since = since;
    try {
      this.#edits(0, [], 0, edits);
    } finally {
      this.#since = undefined;
    }
    const out: Spliced[] = [];
    for (const edit of edits) {
      const last = out.at(-1);
      if (
        last === undefined ||
        "value" in last ||
        "value" in edit ||
        last.to !== edit.from ||
        last.path.length !== edit.path.length ||
        last.path.some((index, at) => edit.path[at] !== index)
      )
        out.push(edit);
      else
        out[out.length - 1] = { ...last, to: edit.to, members: [...last.members, ...edit.members] };
    }
    return out;
  }

  /** Container `handle` as the version held it: none for one made since. */
  #was(handle: number): Node | undefined {
    const since = this.#since;
    if (since !== undefined && handle < since.#nodes.length) return since.#nodes.get(handle);
    const node = this.#held(handle);
    return node.owner === PRISTINE ? node : node.origin;
  }

  #edits(handle: number, path: readonly number[], depth: number, out: Spliced[]): void {
    const node = this.#held(handle);
    const then = this.#was(handle);
    if (node === then) return;
    const body = node.body;
    const was = then?.body;
    if (body.kind === "map" && was?.kind === "map") this.#mapEdits(handle, path, depth, out);
    else if (body.kind === "list" && was?.kind === "list") {
      fits(depth, 1);
      this.#listEdits(handle, undefined, path, depth + 1, out);
    } else if (body.kind === "set" && was?.kind === "set") {
      const gone = was.set.gone();
      const member = (leaf: Leaf): string[] => {
        const value = Members.member(leaf);
        return value === undefined ? [] : [encoded(depth + 1, value)];
      };
      const shown = (leaf: number): number => leaf - gone.filter((held) => held < leaf).length;
      for (const change of body.set.view.changes(was.set.view)) {
        if (change.kind === "region")
          out.push({
            path,
            from: shown(change.from),
            to: shown(change.to),
            members: change.leaves.flatMap(member),
          });
        else
          out.push({
            path,
            from: shown(change.at),
            to: shown(change.at) + (gone.includes(change.at) ? 0 : 1),
            members: member(change.leaf),
          });
      }
    } else out.push({ path, value: this.#json(handle, depth) });
  }

  #mapEdits(handle: number, path: readonly number[], depth: number, out: Spliced[]): void {
    const body = this.#held(handle).body;
    const was = this.#was(handle)?.body;
    if (body.kind !== "map" || was?.kind !== "map") return invariant("a map that is not one");
    const unset = this.#unset(handle, true);
    const gone = new Set(was.map.gone());
    const member = (at: number): number => at - unset.filter((held) => held < at).length;
    for (const change of body.map.view.changes(was.map.view)) {
      if (change.kind === "region") {
        out.push({
          path,
          from: member(change.from),
          to: member(change.to),
          members: change.leaves.flatMap((leaf) => this.#member(handle, leaf, depth) ?? []),
        });
        continue;
      }
      const at = member(change.at);
      const [key, value] = Mapping.entry(change.leaf);
      const nested = this.#key(handle, key);
      if (nested === undefined) {
        const lived = !gone.has(change.at);
        if (lived && value !== undefined)
          out.push({ path: [...path, at], value: encoded(depth + 1, value) });
        else if (lived) out.push({ path, from: at, to: at + 1, members: [] });
        else if (value !== undefined)
          out.push({
            path,
            from: at,
            to: at,
            members: [this.#member(handle, change.leaf, depth) ?? ""],
          });
        continue;
      }
      const now = this.#held(nested).body;
      const then = this.#was(nested)?.body;
      if (now.kind !== "cell" || then?.kind !== "cell")
        this.#edits(nested, [...path, at], depth + 1, out);
      else if (then.cell !== undefined || now.cell !== undefined)
        out.push({
          path,
          from: at,
          to: then.cell === undefined ? at : at + 1,
          members: now.cell === undefined ? [] : [this.#member(handle, change.leaf, depth) ?? ""],
        });
    }
  }

  /**
   * The leaves of map `handle`'s nested cells no write assigned and of its plain keys a fold unset,
   * which it does not render: as the version held them when `then`.
   */
  #unset(handle: number, then: boolean): number[] {
    const node = then ? this.#was(handle) : this.#held(handle);
    const body = node?.body;
    if (body?.kind !== "map") return [];
    const out: number[] = [];
    for (const [key, at] of this.#keys(handle)) {
      const nested = (then ? this.#was(at) : this.#held(at))?.body;
      if (nested?.kind === "cell" && nested.cell === undefined) out.push(body.map.rank(key));
    }
    out.push(...body.map.gone());
    return out.sort((a, b) => a - b);
  }

  /** The members map `handle` renders, as the version held them when `then`. */
  #size(handle: number, then: boolean): number {
    const body = (then ? this.#was(handle) : this.#held(handle))?.body;
    if (body?.kind !== "map") return invariant("the members of a container that is no map");
    return body.map.view.leaves - this.#unset(handle, then).length;
  }

  /**
   * The edits of list `handle`'s sibling list under `parent`, whose items stand at `depth`: the
   * stretches of items it holds otherwise, and within each item both hold, its map's edits and,
   * for a tree node, its children's.
   */
  #listEdits(
    handle: number,
    parent: Id | undefined,
    path: readonly number[],
    depth: number,
    out: Spliced[],
  ): void {
    const body = this.#held(handle).body;
    const was = this.#was(handle)?.body;
    if (body.kind !== "list" || was?.kind !== "list") return invariant("a list that is not one");
    const list = body.list;
    const now = list.list(parent)?.view ?? new View(list.container);
    const then = this.#then(handle, was.list, parent)?.view ?? new View(list.container);
    for (const change of now.changes(then)) {
      if (change.kind === "region") {
        out.push({
          path,
          from: change.from,
          to: change.to,
          members: change.leaves.map((leaf) =>
            this.#itemJson(handle, list, leaf, depth, undefined),
          ),
        });
        continue;
      }
      const item = Id.decode(change.leaf.key);
      const at = item === undefined || list.plain ? undefined : this.#item(handle, item);
      if (item === undefined || at === undefined) {
        out.push({
          path,
          from: change.at,
          to: change.at + 1,
          members: [this.#itemJson(handle, list, change.leaf, depth, undefined)],
        });
        continue;
      }
      const held = [...path, change.at];
      this.#edits(at, held, depth, out);
      if (list.tree && this.#held(at).body.kind === "map")
        this.#listEdits(handle, item, [...held, this.#size(at, true) + 1], depth + 2, out);
    }
  }

  /**
   * The sibling list under `parent` of list `handle` as the version held it (`was`): a paged tree's
   * copy as the field opened it holds only those it restored then, the rest as `page` read them.
   */
  #then(handle: number, was: List, parent: Id | undefined): Sibling | undefined {
    if (!was.paged) return was.list(parent);
    const held = was.restored(parent);
    if (held !== undefined) return held;
    const name = named(Field.#sibling(this.#held(handle).path, parent));
    // One `page` never read stands under an item minted since: the version holds none.
    return this.#lazy?.versioned.get(name) ?? undefined;
  }

  /** Whether a container of `kind` holds a list, whose render is never kept. */
  static #lists(this: void, kind: Kind): boolean {
    if (kind.kind === "list" || kind.kind === "tree") return true;
    return kind.kind === "map" && kind.fields.some(([, nested]) => Field.#lists(nested));
  }

  /** What container `handle` renders, kept once read: none for one that holds a list. */
  #shown(handle: number): Value | undefined {
    const node = this.#held(handle);
    if (Field.#lists(node.kind)) return undefined;
    if (node.shown !== undefined) return node.shown;
    // A render past a bound is no render to compare with: the law runs and refuses the write.
    try {
      node.shown = this.#render(handle, 0);
    } catch (error) {
      if (error instanceof EmbeddedInadmissibleError) return undefined;
      throw error;
    }
    return node.shown;
  }

  /** The container at `path`'s content, as the write law reads it (`Base`). */
  #read(path: Path): Container | undefined {
    const handle = this.#find(path);
    return handle === undefined ? undefined : this.#held(handle).body;
  }

  text(path: Path): Text | undefined {
    const body = this.#read(path);
    return body?.kind === "text" ? body.text : undefined;
  }

  count(path: Path): number {
    const body = this.#read(path);
    return body?.kind === "count" ? body.count : 0;
  }

  cell(path: Path): Value | undefined {
    const body = this.#read(path);
    return body?.kind === "cell" ? body.cell : undefined;
  }

  set(path: Path): readonly Leaf[] {
    const body = this.#read(path);
    return body?.kind === "set" ? body.set.live() : [];
  }

  map(path: Path): ReadonlyMap<string, Value> {
    const body = this.#read(path);
    return body?.kind === "map" ? body.map.plain : new Map();
  }

  each(path: Path, parent: Id | undefined, visit: (item: Id) => void): void {
    const body = this.#read(path);
    if (body?.kind === "list") body.list.each(parent, visit);
  }

  values(path: Path, visit: (value: Value) => void): void {
    const body = this.#read(path);
    if (body?.kind === "list") body.list.values(undefined, visit);
  }

  span(path: Path, from: number, to: number): Leaf[] {
    const body = this.#read(path);
    return body?.kind === "list" ? body.list.span(undefined, from, to) : [];
  }

  spanned(path: Path, from: number, to: number): PageKey[] {
    const body = this.#read(path);
    return body?.kind === "list" ? body.list.spanned(undefined, from, to) : [];
  }

  same(path: Path, written: Value): boolean {
    const handle = this.#find(path);
    const shown = handle === undefined ? undefined : this.#shown(handle);
    return shown !== undefined && Values.equal(shown, written);
  }

  sameItem(path: Path, item: Id, written: Value): boolean {
    const list = this.#find(path);
    const handle = list === undefined ? undefined : this.#item(list, item);
    const shown = handle === undefined ? undefined : this.#shown(handle);
    return shown !== undefined && Field.#sameItem(shown, written);
  }

  /**
   * Whether `written`, an item's value, holds what `shown` renders: its `_id` and `children` are
   * the list's, never the item's own.
   */
  static #sameItem(this: void, shown: Value, written: Value): boolean {
    if (!isObject(shown) || !isObject(written)) return false;
    let held = 0;
    for (const [key, value] of Object.entries(written)) {
      if (key === "_id" || key === "children") continue;
      held += 1;
      const mine = shown[key];
      if (mine === undefined || !Values.equal(mine, value)) return false;
    }
    return held === Object.keys(shown).length;
  }

  /** The list or tree at `path`, this field's own to change (to collect). */
  list(path: Path): List {
    const body = this.#node(this.#handle(path)).body;
    return body.kind === "list" ? body.list : invariant("a container that is no list");
  }
}
