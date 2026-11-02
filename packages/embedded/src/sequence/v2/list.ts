/**
 * Lists, trees and their moves ({@link Placements}): each sibling list (a list's
 * one, a tree's one per parent node) is an order tree of placements and a view tree of the items
 * they render, `0x03 ‖ item(id) ‖ slot` for a list and `0x04 ‖ item(id) ‖ slot ‖ tree(children)`
 * for a tree node. A placement is keyed by its item's id (a first placement) or by the id its move
 * minted ({@link Resolved}), a moved item's placements chained in placement order (`next`) from
 * its first, which names its newest (`latest`). A retraction tags its placements lazily
 * (`retractTag`); a tree node's flag is its newest placement's, and a descendant is retracted only
 * when a law reads it.
 *
 * The sequencer's laws run once a record's edits have placed: a moved item keeps its newest
 * placement alone, and at the head alone an item placed again after it was retracted is taken out,
 * an item a retraction named that a concurrent move placed elsewhere is taken out there, and a tree
 * move that closes a cycle is put back where it stood (the cycle law). A `B`'s fold is a view,
 * placed at seqs past `FOLD`, which keeps what those head laws repair: their reads walk a subtree,
 * which no entry applied to a fold in place could repeat ({@link Fix}).
 * `crates/sequence/src/v2/list.rs` is the same.
 */
import type { Value } from "convex/values";

import {
  EmbeddedInvalidArgumentError,
  EmbeddedInvariantError,
  EmbeddedUnloadedError,
} from "../../lib/error";
import { Hasher } from "../../lib/digest";
import { Domain } from "../../lib/domain";
import { Digest, Grammar } from "../digest";
import { Heap } from "../heap";
import { Id, Writer } from "../id";
import { Values } from "../values";
import type { Change } from "../op";
import { Aliases } from "./aliases";
import { Collect } from "./collect";
import { Held, MARK, OVERRIDE } from "./held";
import { FOLD } from "./integrate";
import { Lane } from "./lane";
import type { Mint } from "./mint";
import { Inline } from "./inline";
import { Ids, Order, type Spot } from "./order";
import type { Content, ListEdit, ListOp } from "./ops";
import { type Range, Resolve } from "./resolve";
import { Run } from "./run";
import { Slots } from "./slots";
import { Sorted } from "../sorted";
import { Starts } from "../starts";
import {
  type Descent,
  type Key,
  type Locator,
  Need,
  type Nodes,
  type Page,
  Pages,
  type Position,
} from "./store";
import { Lazy } from "./summary";
import { Tag } from "./tag";
import type { Lists, Placed, Placing, Roots } from "./text";
import { type Hashes, type Leaf, Row, View } from "./view";
import type {
  Drop as DropLaw,
  Purge as PurgeLaw,
} from "../../../../../docs/spec/fields/drops.yaml";
import type { Resolved } from "../../../../../docs/spec/fields/merge.yaml";
import type { Fix, Placements, Retracted } from "../../../../../docs/spec/fields/conflicts.yaml";
import type { Paged } from "../../../../../docs/spec/storage/component/trees.md";

/** Where a moved item stood at the head before its move: its list and the item before it there. */
export type Left = readonly [Id | undefined, Id | undefined] | undefined;

/** Fresh items a placement made, with their values. */
export type Fresh = (readonly [Id, Value])[];

/**
 * What a record's edits leave for the laws: the items it placed (fresh and moved), those a
 * retraction named that render elsewhere, the items it moved with where each stood, the placements
 * a move found live beside the one it left, and the items it moved that were retracted already.
 */
export class Settle {
  readonly placed: Id[] = [];
  readonly retracted: Id[] = [];
  readonly moved: (readonly [Id, Left])[] = [];
  readonly older: (readonly [Id, Id])[] = [];
  /** Moved items that were retracted before the move placed them again. */
  readonly prior: Id[] = [];
}

/** One placement as the laws read it: its list, its visible rank there, its key and its tag. */
interface Live {
  readonly parent: Id | undefined;
  readonly rank: number;
  readonly key: Id;
  readonly tag: Tag;
}

/** What a placement places: fresh items' values, or an existing item and a plain one's value. */
type Arrival =
  | { readonly kind: "values"; readonly values: readonly Value[] }
  | { readonly kind: "item"; readonly item: Id; readonly value: Value | undefined };

/**
 * What a paged tree reads from its field's directory before a step can go on ({@link Paged}): the
 * sibling list under `parent`, the run of keys filing placement `key`, or every sibling list and
 * run, for a walk over all of them. Tree `container` names it.
 */
export class Miss {
  private constructor(
    readonly container: number,
    readonly kind: "list" | "placement" | "every",
    readonly parent: Id | undefined,
    readonly key: Id | undefined,
    /** What the tree's stale items read too, read with it so the work runs again once for them. */
    readonly also: readonly Miss[] = [],
    /**
     * Nodes whose retraction walk (`List.walk`) the work reads too: read after it, a step of every
     * walk a round, so the work runs again once for the walks rather than once a step.
     */
    readonly walks: readonly Id[] = [],
  ) {}

  static list(this: void, container: number, parent: Id | undefined): Miss {
    return new Miss(container, "list", parent, undefined);
  }

  static placement(this: void, container: number, key: Id): Miss {
    return new Miss(container, "placement", undefined, key);
  }

  static every(this: void, container: number): Miss {
    return new Miss(container, "every", undefined, undefined);
  }

  /** This miss, read with `also` and the walks of `walks`. */
  with(also: readonly Miss[], walks: readonly Id[] = this.walks): Miss {
    return new Miss(this.container, this.kind, this.parent, this.key, also, walks);
  }

  /** The miss a tree's `EmbeddedUnloadedError` carries, or `undefined` for any other error. */
  static decode(this: void, error: unknown): Miss | undefined {
    return error instanceof EmbeddedUnloadedError && error.need instanceof Miss
      ? error.need
      : undefined;
  }

  get name(): string {
    return `${this.kind} ${this.container}:${(this.parent ?? this.key)?.key ?? ""}`;
  }
}

/** A run of placement keys: its first, its length and the list holding it. */
export interface Keyed {
  readonly first: Id;
  readonly len: number;
  readonly parent: Id | undefined;
}

/**
 * One sibling list: its placements' order tree with its writers' overrides and own-authored-delete
 * marks, and the view tree of the items they render.
 */
export class Sibling {
  overrides = new Held(OVERRIDE);
  marks = new Held(MARK);

  /** Whether its directory entry holds its pages (`Inline`). */
  inline = false;

  constructor(
    /** The node it lists the children of; none for a list's one and a tree's root list. */
    readonly parent: Id | undefined,
    public order: Order,
    public view: View,
    /** The list that may change it in place. */
    readonly owner: object,
  ) {}

  /** A copy `owner` may change, sharing the trees until either changes them. */
  copy(owner: object): Sibling {
    const out = new Sibling(this.parent, this.order.clone(), this.view.clone(), owner);
    out.overrides = this.overrides.clone();
    out.marks = this.marks.clone();
    out.inline = this.inline;
    return out;
  }

  /** The bytes its trees' level-0 pages encode to, counted until they pass `limit`. */
  content(limit: number): number {
    const total = this.order.content(limit);
    return total > limit ? total : total + this.view.content(limit - total);
  }

  /** Forget every row its trees were written in (`Trees.forget`). */
  forget(into: Nodes | undefined): void {
    this.order.forget(into);
    this.view.forget(into);
  }

  lane(): Lane {
    return new Lane(this);
  }
}

/**
 * An item's leaf before its slot is known, holding a plain item's value encoded: rebuilt, as every
 * stale leaf, when a root is read.
 */
const pending = (item: Id, value: Value | undefined): Leaf =>
  new Row(item.bytes, 1, new Uint8Array(0), value === undefined ? undefined : Values.encode(value));

const same = (a: Id | undefined, b: Id | undefined): boolean =>
  a === undefined ? b === undefined : a.equals(b);

/** A sibling list's pages take their container when first written. */
/** The page container of a tree no row holds yet, which takes one from the field when it is written. */
export const UNWRITTEN = 0xffffffff;

/** The container a version's tops write their pages under, when they name a page. */
export const written = (roots: Roots): number | undefined =>
  roots.order?.key.position.container ?? roots.view?.container();

/** Lists in Rust's `Option<Id>` order: none first, then by id. */
const lists = (a: Id | undefined, b: Id | undefined): number => {
  if (a === undefined) return b === undefined ? 0 : -1;
  if (b === undefined) return 1;
  return Id.compare(a, b);
};

/**
 * A list or a tree. Every table it keeps is one a clone shares (`Slots`, `Ids`), so a version or a
 * `B` costs a count, not the list.
 */
export class List {
  /** Sibling lists; the root list is the first, and every other is found by its parent node. */
  #lists = new Slots<Sibling>();
  #siblings = new Ids();
  /**
   * The sibling lists, by slot, that may hold a tombstone, a dropped run, an override or a mark:
   * filed when one is taken out or placed on a writer's own branch, unfiled once collection finds
   * one holding none, so the sweeps visit what history holds, never every list.
   */
  #history = new Starts();
  /**
   * Each writer's sibling lists, by slot, holding its overrides or own-authored-delete marks:
   * unfiled once its expiry finds one holding none.
   */
  #writers = new Map<string, { readonly writer: Writer; readonly slots: Starts }>();
  /**
   * Each run of placement keys, found by its first. A tree's runs are filed in its field's
   * directory (`entries`) and read back from it (`keyed`).
   */
  #keys = new Slots<Keyed>();
  #keyed = new Ids();
  /**
   * The firsts of the runs filed since the list was last written, and of those a purge retired:
   * what a persist files in its directory and deletes there. Shared with a clone, as `#keys` is.
   */
  #unfiled = new Sorted<Id>(lists);
  #retired = new Sorted<Id>(lists);
  /** Items whose leaf must be rebuilt before a root is read. */
  #stale = new Sorted<Id>(lists);
  /** Sibling lists changed since they were last written, by their parent (none for the root). */
  #unsaved = new Sorted<Id | undefined>(lists);
  /** Each written sibling list's slot, by its pages' container. */
  #containers = new Starts();
  /** What the sibling lists this list may change in place carry as their owner. */
  #owner: object = {};
  /** The field's reclaims, which every sibling list's order reads its authors through. */
  #aliases = Aliases.empty;
  /**
   * Opened in part (`Field.lazy`): a sibling list or a run of keys it does not hold is read from the
   * directory, where `#absent` and `#unheld` name those it found it holds none of ({@link Paged}).
   */
  #paged = false;
  #absent = new Sorted<Id | undefined>(lists);
  #unheld = new Sorted<Id>(lists);
  /** The placements a purge took out since the open, which no run files any more. */
  #purged = new Slots<Keyed>();
  #gone = new Ids();
  /** A gather (`#gather`) runs: a miss is raised bare, the gather adding what the stale items read. */
  #gathering = false;

  constructor(
    readonly container: number,
    readonly tree: boolean,
    /** Items are plain values, each its own identity, rather than maps. */
    readonly plain: boolean,
  ) {
    this.#lists.push(
      new Sibling(undefined, new Order(container), new View(container), this.#owner),
    );
    if (container !== UNWRITTEN) this.#containers.set(container, 0);
  }

  /** The same list, its tables shared until either changes them. */
  clone(): List {
    const out = new List(this.container, this.tree, this.plain);
    out.#lists = this.#lists.clone();
    out.#siblings = this.#siblings.clone();
    out.#history = this.#history.clone();
    out.#writers = new Map(
      Array.from(this.#writers, ([hex, { writer, slots }]) => [
        hex,
        { writer, slots: slots.clone() },
      ]),
    );
    out.#keys = this.#keys.clone();
    out.#keyed = this.#keyed.clone();
    out.#unfiled = this.#unfiled.clone();
    out.#retired = this.#retired.clone();
    out.#stale = this.#stale.clone();
    out.#unsaved = this.#unsaved.clone();
    out.#containers = this.#containers.clone();
    out.#aliases = this.#aliases;
    out.#paged = this.#paged;
    out.#absent = this.#absent.clone();
    out.#unheld = this.#unheld.clone();
    out.#purged = this.#purged.clone();
    out.#gone = this.#gone.clone();
    this.#owner = {};
    return out;
  }

  #unsave(parent: Id | undefined): void {
    this.#unsaved.add(parent);
  }

  /**
   * The list holding placement `key`, when the list holds it: a list's one for a list, which files
   * no keys, so its order alone answers whether it holds `key`.
   */
  #holding(key: Id): Keyed | undefined {
    if (!this.tree) return { first: key, len: 1, parent: undefined };
    const held = this.#run(key);
    if (held === undefined && this.#unread(key)) this.#miss(Miss.placement(this.container, key));
    return held;
  }

  /** Whether a paged tree has yet to read which run files placement `key`, holding none. */
  #unread(key: Id): boolean {
    if (!this.#paged || this.#unheld.has(key)) return false;
    const at = this.#gone.floor(key);
    const gone = at === undefined ? undefined : this.#purged.get(at);
    return gone === undefined || key.clock >= gone.first.clock + gone.len;
  }

  /** The run of keys the list holds read that files placement `key`: none read. */
  #run(key: Id): Keyed | undefined {
    const at = this.#keyed.floor(key);
    const held = at === undefined ? undefined : this.#keys.get(at);
    return held !== undefined &&
      held.first.writer.equals(key.writer) &&
      key.clock < held.first.clock + held.len
      ? held
      : undefined;
  }

  /**
   * Signal `miss`, with what a root over the stale items reads too, so the work runs again once
   * for all of them, not once each; bare while a gather (`#gather`) collects it.
   */
  #miss(miss: Miss): never {
    if (this.#gathering) throw new EmbeddedUnloadedError(miss);
    throw new EmbeddedUnloadedError(miss.with(this.#stalled(miss)));
  }

  /**
   * What a root over the stale items reads but `miss`: each one's sibling list, its run of keys and
   * the sibling list holding it.
   */
  #stalled(miss: Miss): Miss[] {
    const also = new Map<string, Miss>();
    const want = (held: Miss): void => {
      if (held.name !== miss.name) also.set(held.name, held);
    };
    for (const item of this.#stale.values()) {
      if (this.#found(item) === undefined && !this.#absent.has(item))
        want(Miss.list(this.container, item));
      const run = this.#run(item);
      if (run === undefined) {
        if (this.#unread(item)) want(Miss.placement(this.container, item));
      } else if (
        run.parent !== undefined &&
        this.#found(run.parent) === undefined &&
        !this.#absent.has(run.parent)
      )
        want(Miss.list(this.container, run.parent));
    }
    return [...also.values()];
  }

  /**
   * Run `probe` on each of `items`, a paged tree gathering the misses each raises rather than
   * stopping at the first, and signal them together, with what the stale items read and the walks
   * of `walks` (`Miss.walks`): the work runs again once for every read it names before reading
   * any. Another signal is raised only when no miss is.
   */
  #gather<T>(items: Iterable<T>, probe: (item: T) => void, walks: readonly Id[] = []): void {
    if (!this.#paged) {
      for (const item of items) probe(item);
      return;
    }
    const misses = new Map<string, Miss>();
    let other: unknown;
    this.#gathering = true;
    try {
      for (const item of items)
        try {
          probe(item);
        } catch (error) {
          const miss = Miss.decode(error);
          if (miss !== undefined) misses.set(miss.name, miss);
          else if (error instanceof EmbeddedUnloadedError) other ??= error;
          else throw error;
        }
    } finally {
      this.#gathering = false;
    }
    const [first, ...rest] = misses.values();
    if (first === undefined) {
      if (other !== undefined) throw other;
      return;
    }
    for (const held of this.#stalled(first)) if (!misses.has(held.name)) rest.push(held);
    throw new EmbeddedUnloadedError(first.with(rest, walks));
  }

  /** Whether `node` is retracted, when the list holds it: a walk's read, its answer unused. */
  #walked(node: Id): void {
    if (this.holds(node)) this.retracted(node);
  }

  /**
   * The signals the retraction walks of `nodes` raise, each walk's first, gathered: none once
   * every walk reads only what the list holds.
   */
  walk(nodes: readonly Id[]): EmbeddedUnloadedError[] {
    const out: EmbeddedUnloadedError[] = [];
    this.#gathering = true;
    try {
      for (const node of nodes)
        try {
          this.#walked(node);
        } catch (error) {
          if (!(error instanceof EmbeddedUnloadedError)) throw error;
          out.push(error);
        }
    } finally {
      this.#gathering = false;
    }
    return out;
  }

  /**
   * Signal together what placing `edits` reads that a paged tree has yet to, before any is placed:
   * the sibling lists they place into, the placements they move or retract, and at the head
   * (`head`) the retraction walks the laws take from each node they place under or move. An item
   * `fresh` names is minted by the same record, which no list stands under yet.
   */
  reads(edits: readonly ListEdit[], fresh: (item: Id) => boolean, head: boolean): void {
    if (!this.#paged) return;
    const probes: (() => void)[] = [];
    const walks = new Map<string, Id>();
    const into = (parent: Id | undefined, left: Id | undefined): void => {
      if (parent !== undefined && fresh(parent)) return;
      if (parent !== undefined) probes.push(() => this.#slot(parent));
      if (left !== undefined && !fresh(left))
        probes.push(() => this.list(parent)?.order.locate(left));
      if (head && parent !== undefined) walks.set(parent.key, parent);
    };
    for (const edit of edits)
      if (edit.kind === "place") into(edit.parent, edit.left);
      else if (edit.kind === "retract") probes.push(() => this.#find(edit.range.first));
      else {
        if (!fresh(edit.item)) {
          probes.push(() => this.#find(edit.leaves));
          if (head) walks.set(edit.item.key, edit.item);
        }
        into(edit.parent, edit.left);
      }
    const nodes = [...walks.values()];
    for (const node of nodes) probes.push(() => this.#walked(node));
    this.#gather(probes, (probe) => probe(), nodes);
  }

  /** An item minted after the version a paged tree opened: no sibling list there stands under it. */
  #fresh(item: Id): void {
    if (this.#paged) this.#absent.add(item);
  }

  /** Whether the list holds read what `miss` asks for. */
  answered(miss: Miss): boolean {
    if (!this.#paged) return true;
    if (miss.kind === "list")
      return this.#found(miss.parent) !== undefined || this.#absent.has(miss.parent);
    if (miss.kind === "placement" && miss.key !== undefined)
      return this.#run(miss.key) !== undefined || !this.#unread(miss.key);
    return false;
  }

  /** The list holding placement `key`. */
  holder(key: Id): Id | undefined {
    const held = this.#holding(key);
    if (held === undefined)
      throw new EmbeddedInvariantError("sequence: a placement the list does not hold");
    return held.parent;
  }

  #slot(parent: Id | undefined): number | undefined {
    const at = this.#found(parent);
    if (at === undefined && this.#paged && !this.#absent.has(parent))
      this.#miss(Miss.list(this.container, parent));
    return at;
  }

  /** The slot of the sibling list under `parent` the list holds restored: none read. */
  #found(parent: Id | undefined): number | undefined {
    if (parent === undefined) return 0;
    const at = this.#siblings.floor(parent);
    return at !== undefined && same(this.#lists.get(at).parent, parent) ? at : undefined;
  }

  /** The sibling list under `parent` when the list holds it restored: none read. */
  restored(parent: Id | undefined): Sibling | undefined {
    const at = this.#found(parent);
    return at === undefined ? undefined : this.#lists.get(at);
  }

  get paged(): boolean {
    return this.#paged;
  }

  /** Read the sibling lists and runs from the directory where a lookup steps (`Field.lazy`). */
  page(): void {
    this.#paged = true;
  }

  /** Every sibling list and run was read from the directory: none is looked up there again. */
  unpage(): void {
    this.#paged = false;
  }

  /** The directory holds no sibling list under `parent`. */
  missing(parent: Id | undefined): void {
    this.#absent.add(parent);
  }

  /**
   * The run of keys the directory files at or before placement `key` (`Miss.placement`), held from
   * now on, or with none covering it the placement known held by no list.
   */
  found(key: Id, run: Keyed | undefined): void {
    if (run !== undefined) this.keyed(run.first, run.len, run.parent);
    if (this.#run(key) === undefined) this.#unheld.add(key);
  }

  /** Sibling list `slot`, this list's own to change. */
  #own(slot: number): Sibling {
    const held = this.#lists.get(slot);
    if (held.owner === this.#owner) return held;
    const own = held.copy(this.#owner);
    this.#lists.set(slot, own);
    return own;
  }

  /** Sibling list `parent`, made when first named, this list's own to change. */
  #sibling(parent: Id | undefined): Sibling {
    return this.#own(this.#made(parent));
  }

  /** The slot of sibling list `parent`, made when the list holds none, and marked changed. */
  #made(parent: Id | undefined): number {
    this.#unsave(parent);
    const slot = this.#slot(parent);
    if (slot !== undefined) return slot;
    const container = parent === undefined ? this.container : UNWRITTEN;
    const made = new Sibling(parent, new Order(container), new View(container), this.#owner);
    made.order.aliases = this.#aliases;
    const at = this.#lists.push(made);
    if (parent !== undefined) this.#siblings.set(parent, at);
    return at;
  }

  /** Whether sibling list `sibling` holds no tombstone, dropped run, override or mark. */
  static #clear(this: void, sibling: Sibling): boolean {
    return (
      sibling.order.total === sibling.order.visible &&
      sibling.overrides.length === 0 &&
      sibling.marks.length === 0
    );
  }

  /** Whether sibling list `sibling` holds `writer`'s overrides or own-authored-delete marks. */
  static #kept(this: void, sibling: Sibling, writer: Writer): boolean {
    return (
      sibling.overrides.of(writer).length > 0 ||
      sibling.marks.of(writer).length > 0 ||
      sibling.order.own.of(writer).length > 0
    );
  }

  /**
   * File sibling list `slot` in `history` while it holds anything a sweep reads, and in `holding`
   * under `writer` in `writers` while it holds that writer's overrides or marks.
   */
  #note(slot: number, writer: Writer | undefined): void {
    const sibling = this.#lists.get(slot);
    if (!List.#clear(sibling)) this.#history.set(slot, 1);
    if (writer !== undefined && List.#kept(sibling, writer)) this.#hold(slot, writer);
  }

  #hold(slot: number, writer: Writer): void {
    let held = this.#writers.get(writer.hex);
    if (held === undefined) this.#writers.set(writer.hex, (held = { writer, slots: new Starts() }));
    held.slots.set(slot, 1);
  }

  #held(parent: Id | undefined): Sibling {
    const slot = this.#slot(parent);
    if (slot === undefined)
      throw new EmbeddedInvariantError("sequence: a list the tree does not hold");
    return this.#lists.get(slot);
  }

  /** The sibling list under `parent` (the root list for none). */
  list(parent: Id | undefined): Sibling | undefined {
    const slot = this.#slot(parent);
    return slot === undefined ? undefined : this.#lists.get(slot);
  }

  /**
   * The value of the plain item rendering at visible rank `rank` of list `parent`, decoded from its
   * leaf, which alone holds it.
   */
  #shown(parent: Id | undefined, rank: number): Value | undefined {
    const out: Leaf[] = [];
    this.#held(parent).view.span(rank, rank + 1, out);
    const data = out[0]?.data;
    return data === undefined ? undefined : Values.decode(data);
  }

  /** A plain list item's value where its newest placement renders. */
  value(item: Id): Value | undefined {
    const [parent, spot] = this.#tail(item);
    return spot.run.visible ? this.#shown(parent, spot.visible) : undefined;
  }

  /**
   * A plain item a placement places again, and the value it carries: its leaf left the view when
   * the move took it, so it is the move's (each record that moves a plain item carries it), or
   * else the value of its placement that still renders.
   */
  #carry(content: { readonly item: Id; readonly value: Value | undefined }): Value | undefined {
    if (!this.plain) return undefined;
    return content.value !== undefined ? content.value : this.value(content.item);
  }

  /**
   * File a run of placement keys under the list holding it: a tree's, whose lists `holder` tells
   * apart, filed in its field's directory by the next persist.
   */
  #file(first: Id, len: number, parent: Id | undefined): void {
    if (!this.tree) return;
    this.#keyed.set(first, this.#keys.push({ first, len, parent }));
    this.#unfiled.add(first);
    this.#retired.delete(first);
  }

  /**
   * A run of keys a directory entry files: held from now on, but where the list filed or retired a
   * run at its first since it was written, which is the one it holds.
   */
  keyed(first: Id, len: number, parent: Id | undefined): void {
    if (this.#unfiled.has(first) || this.#retired.has(first)) return;
    this.#keyed.set(first, this.#keys.push({ first, len, parent }));
  }

  /**
   * Take placements `first..first + len`, which a purge took out of one sibling list, out of the
   * runs filing them: each run they cover leaves, and what it holds past them is filed again.
   */
  #unindex(first: Id, len: number): void {
    if (!this.tree) return;
    const end = first.clock + len;
    let at = first;
    while (at.clock < end) {
      const held = this.#holding(at);
      if (held === undefined)
        throw new EmbeddedInvariantError("sequence: a placement the list does not hold");
      const past = held.first.clock + held.len;
      this.#keyed.unfile(held.first, held.first);
      this.#unfiled.delete(held.first);
      this.#retired.add(held.first);
      if (held.first.clock < first.clock)
        this.#file(held.first, first.clock - held.first.clock, held.parent);
      if (past > end) this.#file(new Id(first.writer, end), past - end, held.parent);
      at = new Id(first.writer, past);
    }
    // Marked purged only once every run filing the range is read: a key marked first reads as
    // held by none where a run not yet read must be a miss.
    if (this.#paged) this.#gone.set(first, this.#purged.push({ first, len, parent: undefined }));
  }

  /**
   * The runs a persist files in the directory since the list was last written, and the firsts of
   * those it deletes there.
   */
  entries(): readonly [readonly Keyed[], readonly Id[]] {
    const runs: Keyed[] = [];
    for (const first of this.#unfiled.values()) {
      const run = this.#holding(first);
      if (run === undefined)
        throw new EmbeddedInvariantError("sequence: an unfiled run the list does not hold");
      runs.push(run);
    }
    const out = [runs, this.#retired.values()] as const;
    this.#unfiled = new Sorted<Id>(lists);
    this.#retired = new Sorted<Id>(lists);
    return out;
  }

  /** Placement `key`, where it stands, and its list, when the list holds it. */
  #find(key: Id): readonly [Id | undefined, Spot] | undefined {
    const held = this.#holding(key);
    if (held === undefined) return undefined;
    const slot = this.#slot(held.parent);
    const spot = slot === undefined ? undefined : this.#lists.get(slot).order.locate(key);
    return spot === undefined ? undefined : [held.parent, spot];
  }

  /** Placement `key`, where it stands, and its list. */
  #spot(key: Id): readonly [Id | undefined, Spot] {
    const found = this.#find(key);
    if (found === undefined)
      throw new EmbeddedInvariantError("sequence: a placement the list does not hold");
    return found;
  }

  /** The item a placement places. */
  static item(this: void, spot: Spot): Id {
    const item = spot.run.extra?.item;
    return item === undefined ? spot.id : item.add(spot.offset);
  }

  /** `item`'s newest placement, where it stands, and its list, when the list holds it. */
  #last(item: Id): readonly [Id | undefined, Spot] | undefined {
    const first = this.#find(item);
    if (first === undefined) return undefined;
    const latest = first[1].run.extra?.latest;
    return latest === undefined ? first : this.#find(latest);
  }

  /** `item`'s newest placement, where it stands, and its list. */
  #tail(item: Id): readonly [Id | undefined, Spot] {
    const found = this.#last(item);
    if (found === undefined)
      throw new EmbeddedInvariantError("sequence: a placement the list does not hold");
    return found;
  }

  /** Whether the list holds `item`'s first placement. */
  holds(item: Id): boolean {
    return this.#last(item) !== undefined;
  }

  /**
   * Whether a node above `item` has been collected: a node retracted past every record's reach
   * takes every node under it out of reach with it ({@link Retracted}).
   */
  orphan(item: Id): boolean {
    const seen = new Set<string>();
    let at = item;
    for (;;) {
      if (seen.has(at.key)) return false;
      seen.add(at.key);
      const node = this.#last(at)?.[0];
      if (node === undefined) return false;
      if (!this.holds(node)) return true;
      at = node;
    }
  }

  /** The node `item` renders under: its newest placement's list's, while that placement renders. */
  #parent(item: Id): Id | undefined {
    if (!this.holds(item)) return undefined;
    const [parent, spot] = this.#tail(item);
    return spot.run.visible ? parent : undefined;
  }

  /** Whether `node` stands under `ancestor`, or on a cycle, through the placements that render. */
  #under(node: Id, ancestor: Id): boolean {
    const seen = new Set<string>();
    let at: Id | undefined = node;
    while (at !== undefined) {
      if (at.equals(ancestor) || seen.has(at.key)) return true;
      seen.add(at.key);
      at = this.#parent(at);
    }
    return false;
  }

  /**
   * Whether `item` is retracted, and by which flag: its newest placement's own, or a node's above
   * it whose flag is newer than every placement on the way up to it.
   */
  retracted(item: Id): Tag | undefined {
    const [above, spot] = this.#tail(item);
    const flag = spot.run.retracted;
    if (flag !== undefined) return flag;
    if (!this.tree || !spot.run.visible) return undefined;
    let parent = above;
    let link = spot.tag;
    const seen = new Set<string>([item.key]);
    while (parent !== undefined) {
      const node: Id = parent;
      if (seen.has(node.key)) break;
      seen.add(node.key);
      // A node collection took out was retracted past every record's reach, and every node under it
      // with it.
      if (!this.holds(node)) return new Tag(0, 0);
      const [higher, held] = this.#tail(node);
      const over = held.run.retracted;
      if (over !== undefined) return Tag.compare(link, over) < 0 ? over : undefined;
      if (!held.run.visible) break;
      if (Tag.compare(held.tag, link) > 0) link = held.tag;
      parent = higher;
    }
    return undefined;
  }

  /** An item's map changed: its leaf names the map's root. */
  touch(item: Id): void {
    this.#stale.add(item);
  }

  /** Whether `item`'s newest placement carries a retraction's flag of its own. */
  flagged(item: Id): boolean {
    return this.#tail(item)[1].run.retracted !== undefined;
  }

  /** A list's view changed: its parent node's leaf holds the list's tree. */
  #touched(parent: Id | undefined): void {
    if (this.tree && parent !== undefined) this.#stale.add(parent);
  }

  /** Show `items` from visible rank `rank` of list `parent`, a plain one's leaves holding `values`. */
  #show(
    parent: Id | undefined,
    rank: number,
    items: readonly Id[],
    values: readonly (Value | undefined)[],
  ): void {
    const leaves = items.map((item, at) => pending(item, this.plain ? values[at] : undefined));
    this.#sibling(parent).view.replace(rank, rank, leaves);
    for (const item of items) this.#stale.add(item);
    this.#touched(parent);
  }

  #hide(parent: Id | undefined, from: number, to: number): void {
    const slot = this.#made(parent);
    this.#own(slot).view.replace(from, to, []);
    this.#note(slot, undefined);
    this.#touched(parent);
  }

  /**
   * Chain placement `key` onto `item`'s placements: its newest so far names it next, and its first
   * names it newest.
   */
  #link(item: Id, key: Id): void {
    const [tailParent, prev] = this.#tail(item);
    this.#sibling(tailParent).order.update(prev.total, prev.total + 1, (run) => {
      run.held().next = key;
    });
    const [firstParent, first] = this.#spot(item);
    this.#sibling(firstParent).order.update(first.total, first.total + 1, (run) => {
      run.held().latest = key;
    });
  }

  #origin(parent: Id | undefined, id: Id | undefined): Spot | undefined {
    if (id === undefined) return undefined;
    const spot = this.#held(parent).order.locate(id);
    if (spot === undefined)
      throw new EmbeddedInvariantError("sequence: an origin the list does not hold");
    return spot;
  }

  /**
   * Place a run on `placing.writer`'s branch of list `parent` whose left origin is `left`: fresh
   * items `first..` with their values, or one placement of an existing item keyed `first`.
   */
  #arrive(
    parent: Id | undefined,
    left: Id | undefined,
    first: Id,
    content: Arrival,
    placing: Placing,
    op: { next: number },
  ): Placed {
    const carried = content.kind === "item" ? this.#carry(content) : undefined;
    this.#sibling(parent);
    const origin = this.#origin(parent, left);
    const lane = this.#sibling(parent).lane();
    const frame = lane.frame(placing);
    const placement = lane.integrate(frame, origin, placing);
    const tag = new Tag(placing.seq, op.next);
    op.next += 1;
    const canon = placement.cursor?.id;
    const len = content.kind === "values" ? content.values.length : 1;
    const run = new Run(first, len, canon, placement.depth, tag);
    if (content.kind === "item") run.held().item = content.item;
    lane.insert(placement, run, left, placing);
    if (placing.own) this.#note(this.#made(parent), placing.writer);
    this.#file(first, len, parent);
    let placed: (readonly [Id, Content])[];
    if (content.kind === "values") {
      const items: Id[] = [];
      placed = [];
      content.values.forEach((value, offset) => {
        const item = first.add(offset);
        this.#fresh(item);
        items.push(item);
        placed.push([item, { kind: "value", value }]);
      });
      this.#show(parent, placement.rank, items, content.values);
    } else {
      this.#link(content.item, first);
      placed = [[first, { kind: "item", item: content.item, value: carried }]];
      this.#show(parent, placement.rank, [content.item], [carried]);
    }
    return {
      op: { kind: "list", op: { kind: "place", parent, left: canon, items: placed } },
      rank: placement.rank,
      len,
      visits: placement.visits,
    };
  }

  /**
   * Take placement `key` out under `tag` when it renders: a move's source, a superseded placement
   * or a retracted item's.
   */
  #unplace(key: Id, retract: boolean, fixup: boolean, tag: Tag): Placed | undefined {
    const [parent, spot] = this.#spot(key);
    if (!spot.run.visible) return undefined;
    this.#sibling(parent).lane().take(spot, spot, tag, retract);
    this.#hide(parent, spot.visible, spot.visible + 1);
    return {
      op: { kind: "list", op: { kind: "unplace", target: key, retract, fixup } },
      rank: spot.visible,
      len: 1,
      visits: 0,
    };
  }

  /**
   * Where `item` stands before a move takes it (the cycle law puts it back there), and a live
   * placement of it other than `leaves`, which the move leaves to the laws.
   */
  #standing(item: Id, leaves: Id): readonly [Left, Id | undefined] {
    const [from, spot] = this.#spot(leaves);
    let parent = from;
    let live: Spot | undefined;
    let other: Id | undefined;
    if (spot.run.visible) live = spot;
    else {
      const [held, tail] = this.#tail(item);
      parent = held;
      if (tail.run.visible) {
        live = tail;
        other = tail.id;
      }
    }
    if (live === undefined) return [undefined, other];
    const before =
      live.visible === 0 ? undefined : this.#held(parent).order.seekVisible(live.visible - 1);
    return [[parent, before === undefined ? undefined : List.item(before)], other];
  }

  /** The step of a move that takes `item` from `leaves`: its op, when `leaves` still renders. */
  #leave(
    item: Id,
    leaves: Id,
    placing: Placing,
    op: { next: number },
    settle: Settle,
  ): Placed | undefined {
    const [, spot] = this.#spot(leaves);
    if (!List.item(spot).equals(item))
      throw new EmbeddedInvariantError("sequence: a move from a placement of another item");
    if (placing.seq < FOLD && this.retracted(item) !== undefined) settle.prior.push(item);
    const [left, other] = this.#standing(item, leaves);
    settle.moved.push([item, left]);
    if (other !== undefined) settle.older.push([item, other]);
    if (!spot.run.visible) return undefined;
    const tag = new Tag(placing.seq, op.next);
    op.next += 1;
    return this.#unplace(leaves, false, false, tag);
  }

  /**
   * A retraction's range, expanded at this list into its intervals, each taken out with its
   * subtree's flag; an item the range named that a concurrent move placed elsewhere is left to the
   * laws.
   */
  #retract(range: Range, placing: Placing, op: { next: number }, settle: Settle): Placed[] {
    const parent = this.holder(range.first);
    const sibling = this.#sibling(parent);
    const ends = Lane.ends(sibling.order, range.first, range.last);
    const [intervals, passed] = sibling.lane().select(range, ends, placing);
    if (placing.own) this.#note(this.#made(parent), placing.writer);
    const moved: (readonly [Id, Id])[] = [];
    for (const [from, to] of passed)
      for (let at = from; at < to; at++) {
        const spot = this.#held(parent).order.seek(at);
        if (spot === undefined)
          throw new EmbeddedInvariantError("sequence: a passed placement past the order");
        moved.push([spot.id, List.item(spot)]);
      }
    const out: Placed[] = [];
    for (const interval of intervals) {
      const tag = new Tag(placing.seq, op.next);
      op.next += 1;
      const held = this.#sibling(parent);
      const [low, high] = Lane.ends(held.order, interval.first, interval.last);
      const [from, to] = Lane.ranks(low, high);
      held.lane().take(low, high, tag, true);
      this.#hide(parent, from, to);
      out.push({
        op: { kind: "list", op: { kind: "retract", interval } },
        rank: from,
        len: to - from,
        visits: 0,
      });
    }
    if (placing.seq < FOLD)
      for (const [key, item] of moved)
        if (this.#elsewhere(key, placing.writer)) settle.retracted.push(item);
    return out;
  }

  /**
   * Whether the item placed at `key`, which the record's `B` rendered there and another entry took
   * out since, renders now at a placement no record of `writer` made: its placements after `key`
   * are the moves that took it, none of them the writer's own.
   */
  #elsewhere(key: Id, writer: Writer): boolean {
    let [, last] = this.#spot(key);
    let next = last.run.extra?.next;
    while (next !== undefined) {
      const [, spot] = this.#spot(next);
      if (this.#aliases.of(spot.run.author).equals(writer)) return false;
      next = spot.run.extra?.next;
      last = spot;
    }
    return last.run.visible;
  }

  /**
   * Every placement of `item` that renders, ordered by list and rank: its newest, and the live ones
   * a move found beside the one it left (`older`, each once).
   */
  #live(item: Id, older: ReadonlyMap<string, Id>): Live[] {
    const tail = this.#tail(item)[1].id;
    const keys = [tail];
    for (const key of older.values()) if (!key.equals(tail)) keys.push(key);
    const out: Live[] = [];
    for (const key of keys) {
      const [parent, spot] = this.#spot(key);
      if (spot.run.visible) out.push({ parent, rank: spot.visible, key, tag: spot.tag });
    }
    return out.sort((a, b) => lists(a.parent, b.parent) || a.rank - b.rank);
  }

  /**
   * The laws a record's placements leave ({@link Placements}): its moved items'
   * superseded placements taken out, and at the head its placements of retracted items and the
   * other placements of the items it retracted taken out with their subtrees, and a tree move that
   * closes a cycle put back where it stood.
   */
  settle(settle: Settle, placing: Placing, op: { next: number }): Placed[] {
    const prior = new Set(settle.prior.map((item) => item.key));
    const older = new Map<string, Map<string, Id>>();
    for (const [item, key] of settle.older) {
      let keys = older.get(item.key);
      if (keys === undefined) older.set(item.key, (keys = new Map()));
      keys.set(key.key, key);
    }
    const wanted: (readonly [Id, boolean, boolean])[] = [];
    if (placing.seq < FOLD) {
      this.#gather(settle.placed, (item) => {
        if (prior.has(item.key) || this.retracted(item) !== undefined)
          wanted.push([item, true, false]);
      });
      for (const item of settle.retracted) wanted.push([item, true, false]);
    }
    for (const [item] of settle.moved) wanted.push([item, false, true]);
    // A law run again for an item finds nothing left to take out: each runs once.
    const ran = new Set<string>();
    const none = new Map<string, Id>();
    const out: Placed[] = [];
    for (const [item, retract, keep] of wanted) {
      const law = `${item.key} ${retract} ${keep}`;
      if (ran.has(law)) continue;
      ran.add(law);
      const others = older.get(item.key) ?? none;
      for (;;) {
        let live = this.#live(item, others);
        if (keep) {
          let newest: Tag | undefined;
          for (const held of live) newest = Tag.newest(newest, held.tag);
          if (newest !== undefined) {
            const kept = newest;
            live = live.filter((held) => !held.tag.equals(kept));
          }
        }
        const first = live[0];
        if (first === undefined) break;
        const tag = new Tag(placing.seq, op.next);
        op.next += 1;
        const placed = this.#unplace(first.key, retract, true, tag);
        if (placed !== undefined) out.push(placed);
      }
    }
    if (this.tree && placing.seq < FOLD)
      for (const [item, left] of settle.moved) out.push(...this.#cycle(item, left, placing, op));
    return out;
  }

  /**
   * The cycle law (head only): a moved node whose new parent stands under it is taken out and put
   * back after the node it stood after, under its old parent (the root when that parent now stands
   * under it).
   */
  #cycle(item: Id, left: Left, placing: Placing, op: { next: number }): Placed[] {
    const live = this.#live(item, new Map());
    const held = live[0];
    if (held === undefined || live.length !== 1) return [];
    const parent = held.parent;
    if (parent === undefined) return [];
    if (!parent.equals(item) && !this.#under(parent, item)) return [];
    const key = held.key;
    const out: Placed[] = [];
    const tag = new Tag(placing.seq, op.next);
    op.next += 1;
    const taken = this.#unplace(key, false, true, tag);
    if (taken !== undefined) out.push(taken);
    let back = left?.[0];
    const before = left?.[1];
    if (back !== undefined && (back.equals(item) || this.#under(back, item))) back = undefined;
    let cursor: Spot | undefined;
    if (before !== undefined) {
      const [beforeParent, spot] = this.#tail(before);
      if (same(beforeParent, back) && spot.run.visible) cursor = spot;
    }
    const putBack = new Tag(placing.seq, op.next);
    op.next += 1;
    const revert = new Id(Writer.revert(key), 0);
    const rank = cursor === undefined ? 0 : cursor.visible + 1;
    const canon = cursor?.id;
    const depth = cursor === undefined ? 0 : cursor.depth + 1;
    const run = new Run(revert, 1, canon, depth, putBack);
    run.held().item = item;
    this.#sibling(back).order.insertAfter(cursor, run);
    this.#file(revert, 1, back);
    this.#link(item, revert);
    this.#show(back, rank, [item], []);
    out.push({
      op: {
        kind: "list",
        op: {
          kind: "place",
          parent: back,
          left: canon,
          items: [[revert, { kind: "item", item, value: undefined }]],
        },
      },
      rank,
      len: 1,
      visits: 0,
    });
    return out;
  }

  /**
   * Place a record's edit on `placing.writer`'s branch at the head (or on a `B` it folds into), its
   * ids minted from `mint`: the canonical ops it becomes, numbered on from `op.next`, and the fresh
   * items it placed with their values.
   */
  place(
    edit: ListEdit,
    placing: Placing,
    mint: Mint,
    op: { next: number },
    settle: Settle,
  ): readonly [Placed[], Fresh] {
    if (edit.kind === "place") {
      const first = mint.take(edit.values.length);
      const placed = this.#arrive(
        edit.parent,
        edit.left,
        first,
        { kind: "values", values: edit.values },
        placing,
        op,
      );
      const fresh: Fresh = edit.values.map((value, offset) => [first.add(offset), value]);
      for (const [item] of fresh) settle.placed.push(item);
      return [[placed], fresh];
    }
    if (edit.kind === "retract") return [this.#retract(edit.range, placing, op, settle), []];
    const key = mint.take(1);
    const out: Placed[] = [];
    const left = this.#leave(edit.item, edit.leaves, placing, op, settle);
    if (left !== undefined) out.push(left);
    out.push(
      this.#arrive(
        edit.parent,
        edit.left,
        key,
        { kind: "item", item: edit.item, value: edit.value },
        placing,
        op,
      ),
    );
    settle.placed.push(edit.item);
    return [out, []];
  }

  /**
   * Resolve one positional change on this `B` (its writer's branch at `base`, its in-flight records
   * folded), applying it as it goes: its edit, and the fresh items it placed.
   */
  resolve(
    index: number,
    change: Change,
    placing: Placing,
    mint: Mint,
    op: { next: number },
    settle: Settle,
  ): readonly [ListEdit, Fresh] | undefined {
    let edit: ListEdit;
    if (change.kind === "place") {
      if (change.values.length === 0) return undefined;
      const left = this.#gap(change.parent, change.rank, placing);
      edit = { kind: "place", parent: change.parent, left, values: change.values };
    } else if (change.kind === "retract") {
      const spot = this.#at(change.parent, change.rank);
      if (!List.item(spot).equals(change.id))
        throw new EmbeddedInvalidArgumentError("a retraction of an item not at its rank");
      edit = { kind: "retract", range: { first: spot.id, last: spot.id, frame: index } };
    } else if (change.kind === "move") {
      const spot = this.#at(change.from, change.at);
      if (!List.item(spot).equals(change.id))
        throw new EmbeddedInvalidArgumentError("a move of an item not at its rank");
      const leaves = spot.id;
      const key = mint.take(1);
      const value = this.plain ? this.#shown(change.from, change.at) : undefined;
      this.#leave(change.id, leaves, placing, op, settle);
      const left = this.#gap(change.to, change.rank, placing);
      this.#arrive(change.to, left, key, { kind: "item", item: change.id, value }, placing, op);
      settle.placed.push(change.id);
      return [{ kind: "move", item: change.id, leaves, parent: change.to, left, value }, []];
    } else throw new EmbeddedInvalidArgumentError("a change a list does not take");
    const [, fresh] = this.place(edit, placing, mint, op, settle);
    return [edit, fresh];
  }

  /** The item at visible rank `rank` of list `parent`. */
  #at(parent: Id | undefined, rank: number): Spot {
    const spot = this.#held(parent).order.seekVisible(rank);
    if (spot === undefined) throw new EmbeddedInvalidArgumentError("a rank past the list's end");
    return spot;
  }

  /** The left origin of a placement at visible rank `rank` of list `parent`. */
  #gap(parent: Id | undefined, rank: number, placing: Placing): Id | undefined {
    const sibling = this.#sibling(parent);
    return new Resolve(sibling.order, placing.writer, placing.base).gap(rank)?.id;
  }

  /**
   * Apply another writer's canonical op. `owner` is the writer a Head entry was written for, whose
   * own its placements are. Answers the fresh items it placed with their values.
   */
  apply(op: ListOp, tag: Tag, owner: Writer | undefined): Fresh {
    if (op.kind === "place") return this.#put(op.parent, op.left, op.items, tag, owner);
    if (op.kind === "retract") {
      const parent = this.holder(op.interval.first);
      const sibling = this.#sibling(parent);
      const [low, high] = Lane.ends(sibling.order, op.interval.first, op.interval.last);
      const [from, to] = Lane.ranks(low, high);
      sibling.lane().take(low, high, tag, true);
      this.#hide(parent, from, to);
      return [];
    }
    if (this.#unplace(op.target, op.retract, false, tag) === undefined)
      throw new EmbeddedInvariantError("sequence: an unplace of a placement that does not render");
    return [];
  }

  /** A canonical placement: right after `left`, as its newest child ({@link PurgeLaw}). */
  #put(
    parent: Id | undefined,
    left: Id | undefined,
    items: readonly (readonly [Id, Content])[],
    tag: Tag,
    owner: Writer | undefined,
  ): Fresh {
    let cursor: Spot | undefined;
    if (left !== undefined) {
      cursor = this.#sibling(parent).order.locate(left);
      if (cursor === undefined)
        throw new EmbeddedInvariantError(
          "sequence: a placement after a key the list does not hold",
        );
      if (!cursor.run.visible)
        throw new EmbeddedInvariantError("sequence: a placement after a key that does not render");
    }
    const fresh: Fresh = [];
    let at = 0;
    while (at < items.length) {
      const [key, content] = items[at] as readonly [Id, Content];
      let len = 1;
      if (content.kind === "value")
        for (;;) {
          const next = items[at + len];
          if (next === undefined || next[1].kind !== "value") break;
          if (!key.add(len - 1).precedes(next[0])) break;
          len += 1;
        }
      const rank = cursor === undefined ? 0 : cursor.visible + 1;
      const depth = cursor === undefined ? 0 : cursor.depth + 1;
      const carried = content.kind === "item" ? this.#carry(content) : undefined;
      const run = new Run(key, len, cursor?.id, depth, tag);
      if (owner !== undefined && !owner.equals(key.writer)) run.held().owner = owner;
      if (content.kind === "item") run.held().item = content.item;
      const named = cursor?.total;
      const order = this.#sibling(parent).order;
      order.insertAfter(cursor, run);
      // The left is the run's parent, which any branch reads as its left origin, so its `named`
      // rises to the placement, as the sequencer's raise did.
      if (named !== undefined) order.tag(named, named + 1, new Lazy(undefined, undefined, tag.seq));
      this.#file(key, len, parent);
      if (content.kind === "item") {
        this.#link(content.item, key);
        this.#show(parent, rank, [content.item], [carried]);
      } else {
        const placed: Id[] = [];
        const values: (Value | undefined)[] = [];
        for (let offset = 0; offset < len; offset++) {
          const item = key.add(offset);
          placed.push(item);
          const held = (items[at + offset] as readonly [Id, Content])[1];
          values.push(held.kind === "value" ? held.value : undefined);
          if (held.kind === "value") {
            fresh.push([item, held.value]);
            this.#fresh(item);
          }
        }
        this.#show(parent, rank, placed, values);
      }
      cursor = this.#sibling(parent).order.locate(key.add(len - 1));
      at += len;
    }
    return fresh;
  }

  /**
   * Every item whose leaf a root rebuilds: the stale ones, and in a tree every node above one,
   * whose leaf holds its children's tree.
   */
  stale(): Id[] {
    const out = this.#stale.values();
    if (this.tree) {
      const seen = new Set(out.map((item) => item.key));
      for (let at = 0; at < out.length; at++) {
        const parent = this.#parent(out[at] as Id);
        if (parent !== undefined && !seen.has(parent.key)) {
          seen.add(parent.key);
          out.push(parent);
        }
      }
    }
    return out;
  }

  /** The node depth of `item` in a tree: its ancestors through placements that render. */
  #depth(item: Id): number {
    const seen = new Set<string>();
    let at = item;
    let depth = 0;
    for (;;) {
      const parent = this.#parent(at);
      if (parent === undefined || seen.has(parent.key)) return depth;
      seen.add(parent.key);
      depth += 1;
      at = parent;
    }
  }

  /**
   * Signal for every view page `root` reads unloaded on the way to a stale item's leaf and to each
   * of its parents' that renders, together, so a lazy version is not run again once a page.
   */
  #unloaded(): void {
    const leaves = new Map<number, number[]>();
    const seen = new Set<string>();
    for (const stale of this.#stale.values())
      for (let item: Id | undefined = stale; item !== undefined && !seen.has(item.key);) {
        seen.add(item.key);
        if (!this.holds(item)) break;
        const [parent, spot] = this.#tail(item);
        if (!spot.run.visible) break;
        const slot = this.#slot(parent);
        if (slot === undefined) break;
        const held = leaves.get(slot);
        if (held === undefined) leaves.set(slot, [spot.visible]);
        else held.push(spot.visible);
        item = this.tree ? parent : undefined;
      }
    const keys: Key[] = [];
    const descents: Descent[] = [];
    for (const [slot, at] of leaves) {
      const view = this.#lists.get(slot).view;
      keys.push(...view.unloadedAt(at));
      descents.push({ view, leaves: at });
    }
    const [first, ...also] = keys;
    if (first !== undefined) throw new EmbeddedUnloadedError(Need.page(first, also, descents));
  }

  /**
   * Rebuild every stale leaf from its slot (`slots`: each item's slot bytes by its key, `0x00 ‖
   * val(v)` or `0x01 ‖ kind ‖ root`), a tree's deepest first, each node's leaf over its children's
   * tree; then the list's root, `H(root, tag ‖ tree(L))`.
   */
  root(slots: ReadonlyMap<string, Uint8Array>, hashes: Hashes): Uint8Array {
    const tag = this.tree ? 0x04 : 0x03;
    const heap = new Heap<readonly [number, Id]>((a, b) => a[0] - b[0] || Id.compare(a[1], b[1]));
    this.#unloaded();
    for (const item of this.#stale.values()) heap.push([this.tree ? this.#depth(item) : 0, item]);
    this.#stale = new Sorted<Id>(lists);
    const done = new Set<string>();
    for (;;) {
      const top = heap.pop();
      if (top === undefined) break;
      const [depth, item] = top;
      if (done.has(item.key)) continue;
      done.add(item.key);
      if (!this.holds(item)) continue;
      const [parent, spot] = this.#tail(item);
      if (!spot.run.visible) continue;
      const held: Leaf[] = [];
      if (this.plain) this.#held(parent).view.span(spot.visible, spot.visible + 1, held);
      const data = held[0]?.data;
      const bytes = new Grammar().byte(tag).id(item);
      const slot = slots.get(item.key);
      if (slot !== undefined) bytes.raw(slot);
      else if (data !== undefined)
        bytes.byte(0).raw(new Hasher(Domain.VISIBLE_VALUE).fixed(data).finish());
      else bytes.byte(0).value(null);
      if (this.tree) {
        const children = this.list(item);
        bytes.raw(children === undefined ? Digest.tree(undefined) : children.view.digest(hashes));
      }
      this.#sibling(parent).view.replace(spot.visible, spot.visible + 1, [
        new Row(item.bytes, 1, bytes.bytes, data),
      ]);
      if (this.tree && parent !== undefined && !done.has(parent.key))
        heap.push([Math.max(depth - 1, 0), parent]);
    }
    const tree = this.#lists.get(0).view.digest(hashes);
    return Digest.root(new Grammar().byte(tag).raw(tree));
  }

  /** A reclaim of every sibling list: `Lane.reclaim`, and the lists made later read it too. */
  reclaim(from: Writer, to: Writer): void {
    for (let slot = 0; slot < this.#lists.length; slot++) {
      const own = this.#own(slot);
      own.lane().reclaim(from, to);
      this.#unsave(own.parent);
    }
    const moved = this.#writers.get(from.hex);
    if (moved !== undefined) {
      this.#writers.delete(from.hex);
      for (const slot of moved.slots.keys()) this.#hold(slot, to);
    }
    this.#aliases = this.#aliases.add(from, to);
  }

  /** Every sibling list. */
  siblings(): Sibling[] {
    const out: Sibling[] = [];
    for (let slot = 0; slot < this.#lists.length; slot++) out.push(this.#lists.get(slot));
    return out;
  }

  /**
   * The sibling lists that may hold a tombstone, a dropped run, an override or a mark, by parent:
   * every other one holds none. A slot is the order a version restored or made its list in, which
   * a paged tree's reads decide, so it never orders what a sweep returns.
   */
  history(): Sibling[] {
    return this.#history
      .keys()
      .map((slot) => this.#lists.get(slot))
      .sort((a, b) => lists(a.parent, b.parent));
  }

  /**
   * Whether no sibling list holds a tombstone, dropped run, override or mark, as the last
   * collection found them.
   */
  get settled(): boolean {
    return this.#history.empty;
  }

  /**
   * Drop placements `first..first + len` at head seq `seq`, each stretch of them one sibling list
   * holds together on its own ({@link DropLaw}).
   */
  dropIds(first: Id, len: number, seq: number): void {
    const order = this.#sibling(this.holder(first)).order;
    let at = 0;
    while (at < len) {
      const id = first.add(at);
      const spot = order.locate(id);
      if (spot === undefined)
        throw new EmbeddedInvariantError("sequence: a drop of a placement the list does not hold");
      const count = Math.min(spot.run.len - spot.offset, len - at);
      Collect.drop(order, id, count, seq);
      at += count;
    }
  }

  /**
   * Purge dropped placements `first..first + len`, one run of one sibling list. An item's first
   * placement that names its newest is kept while that placement stands undropped: it is how the
   * item is found.
   */
  purge(first: Id, len: number): boolean {
    const [parent, spot] = this.#spot(first);
    const latest = spot.run.extra?.latest;
    if (latest !== undefined) {
      const tail = this.#find(latest);
      if (tail !== undefined && tail[1].run.dropped === undefined) return false;
    }
    Collect.purge(this.#sibling(parent).order, first, len);
    this.#unindex(first, len);
    return true;
  }

  /** The writers whose overrides, marks or own runs a sibling list holds. */
  holders(): Writer[] {
    const out: Writer[] = [];
    for (const held of this.#writers.values()) if (!held.slots.empty) out.push(held.writer);
    return out;
  }

  /**
   * Whether any sibling list holds `writer`'s overrides or own-authored-delete marks, as its last
   * expiry found them.
   */
  keeps(writer: Writer): boolean {
    return this.#writers.get(writer.hex)?.slots.empty === false;
  }

  /**
   * Clear `writer`'s overrides and own-authored-delete marks its pin `pin` has reached, in the
   * sibling lists `writers` files under it.
   */
  expire(writer: Writer, pin: number): number {
    let gone = 0;
    const holding = this.#writers.get(writer.hex)?.slots;
    for (const slot of holding?.keys() ?? []) {
      const held = this.#lists.get(slot);
      const reached =
        (held.overrides.of(writer)[0]?.placed.seq ?? Number.POSITIVE_INFINITY) <= pin ||
        (held.marks.of(writer)[0]?.seq ?? Number.POSITIVE_INFINITY) <= pin ||
        (held.order.own.of(writer)[0]?.seq ?? Number.POSITIVE_INFINITY) <= pin;
      if (reached) {
        gone += this.#own(slot).lane().expire(writer, pin);
        this.#unsave(held.parent);
      }
      if (!List.#kept(this.#lists.get(slot), writer)) holding?.unfile(slot, slot);
    }
    return gone;
  }

  /**
   * Purge, in every sibling list history holds, each dropped run no record standing at or past
   * `pin` can read ({@link PurgeLaw}), but an item's first placement that names its newest
   * while that stands; a list it leaves holding nothing leaves history.
   */
  collect(pin: number): boolean {
    let purged = false;
    for (const slot of this.#history.keys()) {
      const held = this.#lists.get(slot);
      let at = 0;
      for (;;) {
        const found = this.#lists.get(slot).order.purgeable(at, pin, held.overrides);
        if (found === undefined) break;
        const [next, ready] = found;
        at = next;
        if (ready === undefined) continue;
        const [first, len] = ready;
        if (this.purge(first, len)) {
          this.#unsave(held.parent);
          purged = true;
        } else at = next + len;
      }
      if (List.#clear(this.#lists.get(slot))) this.#history.unfile(slot, slot);
    }
    return purged;
  }

  /**
   * Write every sibling list's pages changed since, into its directory entry or as rows at the
   * store's version (`Inline.persist`): each list's tops and the pages its entry holds, by its
   * parent. A list first written takes its pages' container from `next`, so no two containers of
   * a field write at one position.
   */
  persist(
    nodes: Nodes,
    hashes: Hashes,
    next: { next: number },
  ): (readonly [Id | undefined, Roots, Inline | undefined])[] {
    const unsaved = this.#unsaved.values();
    this.#unsaved = new Sorted<Id | undefined>(lists);
    const out: (readonly [Id | undefined, Roots, Inline | undefined])[] = [];
    for (const parent of unsaved) {
      const slot = this.#slot(parent);
      if (slot === undefined) continue;
      const sibling = this.#own(slot);
      if (sibling.order.container === UNWRITTEN) {
        sibling.order.container = next.next;
        sibling.view.container = next.next;
        this.#containers.set(next.next, slot);
        next.next += 1;
      }
      const [roots, inline] = Inline.persist(nodes, sibling.inline, sibling, (into) => ({
        order: sibling.order.persist(into),
        view: sibling.view.persist(into, hashes),
        marks: undefined,
        starts: undefined,
        aliases: this.#aliases,
        own: sibling.order.own.clone(),
      }));
      sibling.inline = inline !== undefined;
      out.push([parent, roots, inline]);
    }
    return out;
  }

  /**
   * A sibling list a persisted version holds, under `parent`, with its writers' overrides and
   * marks, reading its authors through the field's reclaims as the root list's entry holds them;
   * a plain list's values stay in its leaves; its pages are `inline`'s while its directory entry
   * holds them. Given its overrides and marks as the store
   * kept them (`lists`), a list's trees whose pages are rows are read only where a walk steps
   * (`Order.open`, `View.open`; a plain list's view whole, for the values its leaves hold),
   * `locator` placing the ids no loaded leaf holds, from the pages `nodes` holds read already; else
   * they are read whole and the overrides and marks read off its runs.
   */
  restore(
    parent: Id | undefined,
    nodes: Nodes,
    [roots, inline]: readonly [Roots, Inline | undefined],
    next: { next: number },
    lists?: Lists,
    locator?: Locator,
  ): void {
    let container = written(roots);
    if (container === undefined) {
      container = next.next;
      next.next += 1;
    }
    const lazy = inline !== undefined ? undefined : lists;
    const order = Order.open(container, roots.order, lazy === undefined ? undefined : locator);
    if (parent === undefined) this.#aliases = roots.aliases;
    order.aliases = this.#aliases;
    order.own = roots.own.clone();
    const view = View.open(container, roots.view);
    const orders = roots.order === undefined ? [] : [roots.order.key];
    const views = roots.view?.node.kind === "page" ? [roots.view.node.key] : [];
    const load = (page: Page, key: Key): void => {
      if (page.tree === "order") order.load(page, key);
      else view.load(page, key);
    };
    if (lazy === undefined) Pages.walk(inline ?? nodes, [...orders, ...views], load);
    else {
      Pages.held(nodes, orders, load);
      if (this.plain) Pages.walk(nodes, views, load);
      else Pages.held(nodes, views, load);
    }
    const [overrides, marks] =
      lazy === undefined
        ? Lane.indexed(order)
        : [new Held(OVERRIDE, lazy[0]), new Held(MARK, lazy[1])];
    const sibling = new Sibling(parent, order, view, this.#owner);
    sibling.overrides = overrides;
    sibling.marks = marks;
    sibling.inline = inline !== undefined;
    this.#unsaved.delete(parent);
    let slot = this.#found(parent);
    if (slot !== undefined) {
      const old = this.#lists.get(slot).order.container;
      if (old !== UNWRITTEN) this.#containers.unfile(old, old);
      this.#lists.set(slot, sibling);
    } else {
      slot = this.#lists.push(sibling);
      if (parent !== undefined) this.#siblings.set(parent, slot);
    }
    this.#containers.set(container, slot);
    this.#note(slot, undefined);
    for (const writer of [...overrides.writers(), ...marks.writers(), ...order.own.writers()])
      this.#hold(slot, writer);
  }

  /** Fill the unloaded page at `key`'s position, of the sibling list its container names. */
  load(page: Page, key: Key): void {
    const sibling = this.#container(key.position.container);
    if (sibling === undefined) return;
    if (page.tree === "order") sibling.order.load(page, key);
    else sibling.view.load(page, key);
  }

  /** Whether the sibling list a position's container names holds its page loaded. */
  knows(position: Position): boolean {
    const sibling = this.#container(position.container);
    if (sibling === undefined) return false;
    return position.tree === "order" ? sibling.order.knows(position) : sibling.view.knows(position);
  }

  #container(container: number): Sibling | undefined {
    const slot =
      this.#containers.below(container) === container
        ? this.#containers.floor(container)
        : undefined;
    return slot === undefined ? undefined : this.#lists.get(slot);
  }

  /** A walk that visits every node of a paged tree reads every sibling list first. */
  #whole(): void {
    if (this.#paged) this.#miss(Miss.every(this.container));
  }

  /** Visit the values plain list `parent` renders, in order, as its leaves hold them. */
  values(parent: Id | undefined, visit: (value: Value) => void): void {
    this.#whole();
    this.list(parent)?.view.each((leaf) =>
      visit(leaf.data === undefined ? null : Values.decode(leaf.data)),
    );
  }

  /** Visit the items list `parent` renders, in order, building nothing. */
  each(parent: Id | undefined, visit: (item: Id) => void): void {
    this.#whole();
    this.list(parent)?.view.each((leaf) => {
      const id = Id.decode(leaf.key);
      if (id !== undefined) visit(id);
    });
  }

  /** The leaves of list `parent` at ranks `from..to`, in order. */
  span(parent: Id | undefined, from: number, to: number): Leaf[] {
    const out: Leaf[] = [];
    this.list(parent)?.view.span(from, to, out);
    return out;
  }

  spanned(parent: Id | undefined, from: number, to: number): Key[] {
    const leaves: number[] = [];
    for (let at = from; at < to; at++) leaves.push(at);
    return this.list(parent)?.view.unloadedAt(leaves) ?? [];
  }

  /** The leaves of list `parent`, in order: a whole-value read. */
  leaves(parent: Id | undefined): Leaf[] {
    this.#whole();
    return this.list(parent)?.view.all() ?? [];
  }

  /** The items list `parent` renders, in order. */
  items(parent: Id | undefined): Id[] {
    this.#whole();
    const held = this.list(parent);
    if (held === undefined) return [];
    const out: Id[] = [];
    for (const leaf of held.view.all()) {
      const id = Id.decode(leaf.key);
      if (id !== undefined) out.push(id);
    }
    return out;
  }
}
