import { EmbeddedInvariantError } from "../../lib/error";
import { advance, scalars } from "../../sequence/text/delta";
import type { Doc, Id, MutationCtx } from "../server";
import type { Place } from "./rendered";
import type { Splice } from "./splices";

/** One field's rendered document. */
export type Node = Extract<Doc<"rendered">, { part: number }>;

/** A node's content: a leaf's scalars, or an interior node's children and their scalar counts. */
export type Body =
  | { readonly text: string }
  | { readonly parts: readonly number[]; readonly counts: readonly number[] };

interface Slot {
  readonly id: Id<"rendered"> | undefined;
  body: Body;
  dirty: boolean;
}

interface Entry {
  readonly part: number;
  readonly n: number;
}

/**
 * Scalars a leaf holds at most, and children an interior node names: what a write in one place
 * rewrites besides the root, so a value of any size is written a bounded node a level per change.
 * A leaf is at most four UTF-8 bytes a scalar, far inside a document.
 */
const LEAF = 1024;
const FAN = 32;

const missing = () => new EmbeddedInvariantError("sequencer: a field's rendered node");

/**
 * A field's rendered value as the tree of documents that holds it (`rendered`): leaves of its
 * scalars in order, under interior nodes naming each child's part and scalar count, every leaf at
 * one depth, the root at part 0. A splice reads the nodes on its path and rewrites those it
 * changes: a leaf past `LEAF` scalars splits, one under a quarter of it joins a neighbour, and an
 * interior node does the same by `FAN` children, so a batch writes what it changed and a
 * logarithmic path, whatever the value's size. Nothing is written until `write`.
 */
export class Rope {
  readonly #slots = new Map<number, Slot>();
  /** The stored nodes this rope's splices took out, by part, deleted at `write`. */
  readonly #gone = new Map<number, Id<"rendered">>();
  #next: number;
  /** Whether every stored node is read. */
  #whole = false;

  private constructor(
    private readonly db: MutationCtx["db"],
    readonly place: Place,
    readonly ref: string,
    readonly json: boolean,
    /** The head's seq the root holds. */
    readonly seq: number,
    root: Slot,
    next: number,
  ) {
    this.#slots.set(0, root);
    this.#next = next;
  }

  /** The field `ref` names, its root read. */
  static async open(this: void, db: MutationCtx["db"], ref: string): Promise<Rope> {
    const root = await Rope.#read(db, ref, 0);
    const { table, rowId, field } = root;
    return new Rope(
      db,
      { table, rowId, field },
      ref,
      root.json === true,
      root.seq ?? 0,
      Rope.#stored(root),
      root.next ?? 1,
    );
  }

  /** A field no document holds yet, empty: a text, or a value written as its Convex JSON. */
  static fresh(this: void, db: MutationCtx["db"], place: Place, ref: string, json: boolean): Rope {
    return new Rope(db, place, ref, json, 0, { id: undefined, body: { text: "" }, dirty: true }, 1);
  }

  /** The string the nodes of one field hold, from its root, each node by its part. */
  static join(this: void, body: (part: number) => Body | undefined): string {
    const pieces: string[] = [];
    const stack = [0];
    for (let part = stack.pop(); part !== undefined; part = stack.pop()) {
      const node = body(part);
      if (node === undefined) throw missing();
      if ("text" in node) pieces.push(node.text);
      else for (let at = node.parts.length - 1; at >= 0; at--) stack.push(node.parts[at] ?? -1);
    }
    return pieces.join("");
  }

  static body(this: void, node: Node): Body {
    if (node.parts === undefined) return { text: node.text ?? "" };
    if (node.counts === undefined) throw missing();
    return { parts: node.parts, counts: node.counts };
  }

  /** Read every stored node this rope has not, in one range. */
  async load(): Promise<void> {
    if (this.#whole) return;
    for (const node of await this.db
      .query("rendered")
      .withIndex("by_ref_and_part", (q) => q.eq("ref", this.ref))
      .collect())
      if ("part" in node && !this.#slots.has(node.part) && !this.#gone.has(node.part))
        this.#slots.set(node.part, Rope.#stored(node));
    this.#whole = true;
  }

  /** The whole string, every node read. */
  async value(): Promise<string> {
    await this.load();
    return Rope.join((part) => this.#slots.get(part)?.body);
  }

  /** Apply `splices`, ascending and each in the string before any of them, from the last. */
  async apply(splices: readonly Splice[]): Promise<void> {
    for (let at = splices.length - 1; at >= 0; at--) {
      const splice = splices[at];
      if (splice === undefined || (splice.del === 0 && splice.text === "")) continue;
      if (splice.at < 0 || splice.at + splice.del > (await this.count()))
        throw new EmbeddedInvariantError("sequencer: a rendered splice past its value");
      await this.#root(await this.#edit(0, splice.at, splice.del, splice.text));
    }
  }

  /** The scalars the value holds. */
  async count(): Promise<number> {
    const body = (await this.#slot(0)).body;
    return "text" in body ? scalars(body.text) : body.counts.reduce((sum, n) => sum + n, 0);
  }

  /** Write the nodes the splices changed, the root at `seq`, and delete those they took out. */
  async write(seq: number): Promise<void> {
    const writes: Promise<unknown>[] = [...this.#gone.values()].map((id) => this.db.delete(id));
    for (const [part, slot] of this.#slots) {
      if (!slot.dirty && part !== 0) continue;
      const doc = {
        ...this.place,
        part,
        ref: this.ref,
        ...(part === 0
          ? {
              seq,
              ...(this.#next > 1 ? { next: this.#next } : {}),
              ...(this.json ? { json: true } : {}),
            }
          : {}),
        ...("text" in slot.body
          ? { text: slot.body.text }
          : { parts: [...slot.body.parts], counts: [...slot.body.counts] }),
      };
      writes.push(
        slot.id === undefined ? this.db.insert("rendered", doc) : this.db.replace(slot.id, doc),
      );
    }
    await Promise.all(writes);
  }

  /** `part` with `del` scalars at `at` replaced by `text`: the entries that stand for it now. */
  async #edit(part: number, at: number, del: number, text: string): Promise<Entry[]> {
    const body = (await this.#slot(part)).body;
    if ("text" in body) {
      const from = advance(body.text, 0, at);
      return this.#leaves(
        part,
        body.text.slice(0, from) + text + body.text.slice(advance(body.text, from, del)),
      );
    }
    const entries = body.parts.map((child, at): Entry => ({
      part: child,
      n: body.counts[at] ?? 0,
    }));
    // An insertion at a boundary goes to the end of the child before it, a deletion to the start
    // of the child after it.
    let first = 0;
    let start = 0;
    for (; first < entries.length - 1; first++) {
      const n = entries[first]?.n ?? 0;
      if (start + n > at || (start + n === at && text !== "")) break;
      start += n;
    }
    const edited: Entry[] = [];
    let end = first;
    let offset = at - start;
    let left = del;
    let insert = text;
    do {
      const child = entries[end];
      if (child === undefined) throw missing();
      const cut = Math.min(child.n - offset, left);
      if (offset === 0 && cut === child.n && insert === "") await this.#drop(child.part);
      else edited.push(...(await this.#edit(child.part, offset, cut, insert)));
      left -= cut;
      insert = "";
      offset = 0;
      end++;
    } while (left > 0);
    const kept: Entry[] = [];
    for (const entry of edited)
      if (entry.n > 0) kept.push(entry);
      else await this.#drop(entry.part);
    const children = [...entries.slice(0, first), ...kept, ...entries.slice(end)];
    await this.#balance(children, first, first + kept.length);
    return this.#inners(part, children);
  }

  /** Join each thin child of `children[from, to)` with a neighbour, in place. */
  async #balance(children: Entry[], from: number, to: number): Promise<void> {
    let at = from;
    let end = to;
    while (at < end && at < children.length && children.length > 1) {
      const entry = children[at];
      if (entry === undefined || !(await this.#thin(entry))) {
        at++;
        continue;
      }
      const left = at + 1 < children.length ? at : at - 1;
      const [a, b] = [children[left], children[left + 1]];
      if (a === undefined || b === undefined) throw missing();
      const joined = await this.#join(a, b);
      children.splice(left, 2, ...joined);
      end = Math.max(left + joined.length, end + joined.length - 2);
      at = joined.length === 1 ? left : left + joined.length;
    }
  }

  async #thin(entry: Entry): Promise<boolean> {
    const body = (await this.#slot(entry.part)).body;
    return "text" in body ? entry.n < LEAF / 4 : body.parts.length < FAN / 4;
  }

  /** Two neighbours as one node, split again evenly when that holds too much. */
  async #join(a: Entry, b: Entry): Promise<Entry[]> {
    const [x, y] = [(await this.#slot(a.part)).body, (await this.#slot(b.part)).body];
    this.#forget(b.part);
    if ("text" in x && "text" in y) return this.#leaves(a.part, x.text + y.text);
    if ("parts" in x && "parts" in y)
      return this.#inners(a.part, [...Rope.#entries(x), ...Rope.#entries(y)]);
    throw missing();
  }

  /** `text` as leaves of at most `LEAF` scalars, evenly, the first at `part`. */
  #leaves(part: number, text: string): Entry[] {
    const n = scalars(text);
    const pieces = Math.max(1, Math.ceil(n / LEAF));
    const out: Entry[] = [];
    for (let piece = 0, from = 0, done = 0; piece < pieces; piece++) {
      const size = Math.ceil((n - done) / (pieces - piece));
      const to = advance(text, from, size);
      const target = piece === 0 ? part : this.#next++;
      this.#put(target, { text: text.slice(from, to) });
      out.push({ part: target, n: size });
      from = to;
      done += size;
    }
    return out;
  }

  /** `children` under interior nodes of at most `FAN`, evenly, the first at `part`. */
  #inners(part: number, children: readonly Entry[]): Entry[] {
    const pieces = Math.max(1, Math.ceil(children.length / FAN));
    const out: Entry[] = [];
    for (let piece = 0, from = 0; piece < pieces; piece++) {
      const to = from + Math.ceil((children.length - from) / (pieces - piece));
      const group = children.slice(from, to);
      const target = piece === 0 ? part : this.#next++;
      this.#put(target, { parts: group.map((e) => e.part), counts: group.map((e) => e.n) });
      out.push({ part: target, n: group.reduce((sum, e) => sum + e.n, 0) });
      from = to;
    }
    return out;
  }

  /**
   * The root over what an edit of it left: under new levels when it split (its part moves, as the
   * root stays at part 0), and taking its only child's place while it has one.
   */
  async #root(entries: readonly Entry[]): Promise<void> {
    if (entries.length > 1) {
      const moved = this.#next++;
      this.#put(moved, (await this.#slot(0)).body);
      let level = entries.map((entry) => (entry.part === 0 ? { part: moved, n: entry.n } : entry));
      while (level.length > FAN) level = this.#inners(this.#next++, level);
      this.#put(0, { parts: level.map((e) => e.part), counts: level.map((e) => e.n) });
      return;
    }
    for (;;) {
      const body = (await this.#slot(0)).body;
      if ("text" in body || body.parts.length > 1) return;
      const only = body.parts[0];
      if (only === undefined) {
        this.#put(0, { text: "" });
        return;
      }
      const child = (await this.#slot(only)).body;
      this.#forget(only);
      this.#put(0, child);
    }
  }

  /** Take out `part` and everything beneath it. */
  async #drop(part: number): Promise<void> {
    const body = (await this.#slot(part)).body;
    if ("parts" in body) for (const child of body.parts) await this.#drop(child);
    this.#forget(part);
  }

  #forget(part: number): void {
    const slot = this.#slots.get(part);
    this.#slots.delete(part);
    if (slot?.id !== undefined) this.#gone.set(part, slot.id);
  }

  #put(part: number, body: Body): void {
    const slot = this.#slots.get(part);
    if (slot === undefined) this.#slots.set(part, { id: undefined, body, dirty: true });
    else {
      slot.body = body;
      slot.dirty = true;
    }
  }

  async #slot(part: number): Promise<Slot> {
    const held = this.#slots.get(part);
    if (held !== undefined) return held;
    if (this.#whole || this.#gone.has(part)) throw missing();
    const slot = Rope.#stored(await Rope.#read(this.db, this.ref, part));
    this.#slots.set(part, slot);
    return slot;
  }

  static async #read(this: void, db: MutationCtx["db"], ref: string, part: number): Promise<Node> {
    const node = await db
      .query("rendered")
      .withIndex("by_ref_and_part", (q) => q.eq("ref", ref).eq("part", part))
      .unique();
    if (node === null || !("part" in node)) throw missing();
    return node;
  }

  static #stored(this: void, node: Node): Slot {
    return { id: node._id, body: Rope.body(node), dirty: false };
  }

  static #entries(this: void, body: { parts: readonly number[]; counts: readonly number[] }) {
    return body.parts.map((part, at): Entry => ({ part, n: body.counts[at] ?? 0 }));
  }
}
