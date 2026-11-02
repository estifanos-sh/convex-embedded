import { EmbeddedInvariantError } from "../../lib/error";
import { pointerPart } from "../../schema/id";
import { Schema, type Kind } from "../../sequence/schema";
import { advance, scalars } from "../../sequence/text/delta";
import type { Spliced } from "../../sequence/v2/field";
import type { Infer } from "convex/values";
import type { Doc, Id, MutationCtx } from "../server";
import type { Fresh, Head } from "./fields";
import type { ropeValidator } from "./head";
import type { Place } from "./shown";
import { type Count, Store } from "./store";
import type {
  Outline as OutlineLaw,
  Root as RootLaw,
} from "../../../../../docs/spec/storage/component/rendered.md";

/** A field's rendered root node, as its head holds it ({@link RootLaw}). */
export type Root = Infer<typeof ropeValidator>;

/** One field's rendered document. */
export type Node = Doc<"rendered">;

/**
 * A node's content: a leaf's scalars, or an interior node's children, their scalar counts and
 * their shapes, `SHAPE` numbers each.
 */
export type Body =
  | { readonly text: string }
  | {
      readonly parts: readonly number[];
      readonly counts: readonly number[];
      readonly shapes: readonly number[];
    };

interface Slot {
  readonly id: Id<"rendered"> | undefined;
  /** The stored node's size, as read: none for a node not stored yet. */
  readonly size: number;
  body: Body;
  dirty: boolean;
}

/** A replacement in a string: `del` scalars at scalar `at` give way to `text`. */
export interface Splice {
  readonly at: number;
  readonly del: number;
  readonly text: string;
}

/** A rendered JSON text's members, where `Rope.splice` finds an edit's place in it. */
export interface Members {
  count(): Promise<number>;
  /**
   * Where member `index` of the container opening at `container`, its commas at `level`, starts;
   * or where it closes, when it holds no more members than `index`.
   */
  member(
    container: number,
    level: number,
    index: number,
  ): Promise<{ readonly at: number; readonly end: boolean }>;
  /** Where the value of member `index` of the container opening at `container` starts. */
  valued(container: number, level: number, index: number): Promise<number>;
  /** Where the value starting at `at`, its commas at `level`, ends. */
  closing(at: number, level: number): Promise<number>;
}

interface Entry {
  readonly part: number;
  readonly n: number;
  readonly shape: readonly number[];
}

/** Where a scan of the JSON stands: its depth, and out of a string (0), in one (1) or escaping (2). */
interface Cursor {
  depth: number;
  state: number;
}

/**
 * What a scan seeks: the `k`-th comma at `level` or the first structural character below it, the
 * first colon out of a string, or the first character.
 */
type Want =
  | { readonly kind: "level"; readonly level: number; k: number }
  | { readonly kind: "colon" }
  | { readonly kind: "char" };

interface Found {
  readonly at: number;
  readonly char: string;
}

export interface Lazy {
  readonly at: string;
  readonly list: boolean;
}

interface Open {
  readonly at: number;
  readonly key: string;
  readonly list: boolean;
  lazy: boolean;
}

/**
 * Scalars a leaf holds at most, and children an interior node names: what a write in one place
 * rewrites besides the root, so a value of any size is written a bounded node a level per change.
 * A leaf is at most four UTF-8 bytes a scalar, far inside a document.
 */
const LEAF = 1024;
const FAN = 32;

/**
 * A run of JSON's shape, for each state a scan enters it in: the state it leaves in, the depth it
 * moves by, the least level of a structural character in it (`NONE` when it holds none) and the
 * commas at that level. An opening bracket's level is the depth before it, a closing one's the
 * depth after it and a comma's the depth at it, so a container's commas stand one level past its
 * brackets and anything nested in it further still: a scan passes over a child whose shape cannot
 * hold what it seeks.
 */
const SHAPE = 12;
const NONE = 2 ** 30;
const EMPTY: readonly number[] = [0, 0, NONE, 0, 1, 0, NONE, 0, 2, 0, NONE, 0];

const missing = () => new EmbeddedInvariantError("sequencer: a field's rendered node");

function read(numbers: readonly number[], at: number): number {
  const n = numbers[at];
  if (n === undefined) throw missing();
  return n;
}

/** Step `cursor` over `char`: the level of a structural character, none for any other. */
function step(cursor: Cursor, char: string): number | undefined {
  if (cursor.state === 2) {
    cursor.state = 1;
    return undefined;
  }
  if (cursor.state === 1) {
    if (char === "\\") cursor.state = 2;
    else if (char === '"') cursor.state = 0;
    return undefined;
  }
  switch (char) {
    case '"':
      cursor.state = 1;
      return undefined;
    case "{":
    case "[":
      return cursor.depth++;
    case "}":
    case "]":
      return --cursor.depth;
    case ",":
      return cursor.depth;
    default:
      return undefined;
  }
}

/** Whether `char`, met in `state` at `level`, is what `want` seeks, counting the commas it passes. */
function hit(want: Want, state: number, char: string, level: number | undefined): boolean {
  if (want.kind === "char") return true;
  if (want.kind === "colon") return state === 0 && char === ":";
  if (level === undefined) return false;
  return level < want.level || (char === "," && level === want.level && --want.k === 0);
}

/** A leaf's shape. */
function shaped(text: string): number[] {
  const out: number[] = [];
  for (let state = 0; state < 3; state++) {
    const cursor = { depth: 0, state };
    let least = NONE;
    let commas = 0;
    for (const char of text) {
      const level = step(cursor, char);
      if (level === undefined || level > least) continue;
      if (level < least) commas = 0;
      least = level;
      if (char === ",") commas++;
    }
    out.push(cursor.state, cursor.depth, least, commas);
  }
  return out;
}

/** The shape of `a` and then `b`. */
function composed(a: readonly number[], b: readonly number[]): number[] {
  const out: number[] = [];
  for (let state = 0; state < 3; state++) {
    const depth = read(a, 4 * state + 1);
    const least = read(a, 4 * state + 2);
    const next = 4 * read(a, 4 * state);
    const later = read(b, next + 2) >= NONE ? NONE : depth + read(b, next + 2);
    const min = Math.min(least, later);
    out.push(
      read(b, next),
      depth + read(b, next + 1),
      min,
      (least === min ? read(a, 4 * state + 3) : 0) + (later === min ? read(b, next + 3) : 0),
    );
  }
  return out;
}

/**
 * A field's rendered value as the tree of documents that holds it (`rendered`): leaves of its
 * scalars in order, under interior nodes naming each child's part and scalar count, every leaf at
 * one depth, the root at part 0 (held by its head). A splice reads the nodes on its path and rewrites those it
 * changes: a leaf past `LEAF` scalars splits, one under a quarter of it joins a neighbour, and an
 * interior node does the same by `FAN` children, so a batch writes what it changed and a
 * logarithmic path, whatever the value's size. An interior node keeps each child's JSON shape
 * beside its count, so a field's edit (`render`) finds the members it names along one path a
 * level. Nothing is written until `write`.
 */
export class Rope implements Members {
  readonly #slots = new Map<number, Slot>();
  /** The stored nodes this rope's splices took out, by part, deleted at `write`. */
  readonly #gone = new Map<number, { readonly id: Id<"rendered">; readonly size: number }>();
  #next: number;
  /** Whether every stored node is read. */
  #whole = false;

  private constructor(
    private readonly db: MutationCtx["db"],
    readonly place: Place,
    readonly ref: string,
    readonly json: boolean,
    root: Slot,
    next: number,
  ) {
    this.#slots.set(0, root);
    this.#next = next;
  }

  /** The most `splices` add to the nodes and read: an interior node holds at least `FAN / 4`. */
  static grown(
    this: void,
    place: Place,
    ref: string,
    bytes: number,
    splices: number,
    held: number,
  ): Count & { readonly queries: number } {
    if (splices === 0) return { rows: 0, bytes: 0, queries: 0 };
    const leaves = Math.ceil(bytes / LEAF) + splices;
    let levels = 1;
    for (let reach = FAN / 4; reach < held + leaves; reach *= FAN / 4) levels += 1;
    const inners = Math.ceil(leaves / (FAN / 2)) + splices * levels;
    const rows = leaves + inners;
    const row = Store.size({ ...place, part: 0, ref, text: "" });
    const entry =
      Store.size({ parts: [0], counts: [0], shapes: Array<number>(SHAPE).fill(0) }) -
      Store.size({ parts: [], counts: [], shapes: [] });
    return { rows, bytes: bytes + rows * (row + entry), queries: 1 + 2 * splices * levels };
  }

  /** The field `head` heads, its root from the head. */
  static open(this: void, db: MutationCtx["db"], head: Head | Fresh): Rope {
    const { table, rowId, name, rendered } = head;
    if (table === undefined || rowId === undefined || name === undefined || rendered === undefined)
      throw missing();
    return new Rope(
      db,
      { table, rowId, field: name },
      head.field,
      rendered.json === true,
      { id: undefined, size: Store.size(rendered), body: Rope.body(rendered), dirty: false },
      rendered.next ?? 1,
    );
  }

  /** A field no document holds yet, empty: a text, or a value written as its Convex JSON. */
  static fresh(this: void, db: MutationCtx["db"], place: Place, ref: string, json: boolean): Rope {
    const root = { id: undefined, size: 0, body: { text: "" }, dirty: true };
    return new Rope(db, place, ref, json, root, 1);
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

  static body(this: void, node: Node | Root): Body {
    if (node.parts === undefined) return { text: node.text ?? "" };
    if (node.counts === undefined || node.shapes === undefined) throw missing();
    return { parts: node.parts, counts: node.counts, shapes: node.shapes };
  }

  /** {@link OutlineLaw} */
  static async outline(
    this: void,
    root: Root,
    kind: Kind,
    nodes: (parts: readonly number[]) => Promise<ReadonlyMap<number, Body>>,
  ): Promise<{ readonly json: string; readonly lazy: readonly Lazy[] }> {
    const list = kind.kind === "list" || kind.kind === "tree" || kind.kind === "set";
    const deep = list ? 1 : 2;
    const held = new Map<number, Body>([[0, Rope.body(root)]]);
    const passed = new Set<number>();
    const take = async (parts: readonly number[]): Promise<void> => {
      for (const [part, body] of await nodes(parts)) held.set(part, body);
    };
    let level = [{ part: 0, cursor: { depth: 0, state: 0 } }];
    while (level.length > 0) {
      const next: { part: number; cursor: Cursor }[] = [];
      for (const { part, cursor } of level) {
        const body = held.get(part);
        if (body === undefined) throw missing();
        if ("text" in body) continue;
        const at = { ...cursor };
        for (const [index, child] of body.parts.entries()) {
          const shape = SHAPE * index + 4 * at.state;
          const least = read(body.shapes, shape + 2);
          if (at.depth >= deep && (least >= NONE || at.depth + least >= deep)) passed.add(child);
          else next.push({ part: child, cursor: { ...at } });
          at.state = read(body.shapes, shape);
          at.depth += read(body.shapes, shape + 1);
        }
      }
      if (list && passed.size > 0) return { json: "null", lazy: [{ at: "", list: true }] };
      await take(next.map(({ part }) => part));
      level = next;
    }
    for (;;) {
      const outlined = Rope.#outlined(held, passed, kind);
      if (!("read" in outlined)) return outlined;
      let below = outlined.read;
      while (below.length > 0) {
        for (const part of below) passed.delete(part);
        await take(below);
        below = below.flatMap((part) => {
          const body = held.get(part);
          return body === undefined || "text" in body ? [] : body.parts;
        });
      }
    }
  }

  static #outlined(
    this: void,
    held: ReadonlyMap<number, Body>,
    passed: ReadonlySet<number>,
    kind: Kind,
  ): { readonly json: string; readonly lazy: readonly Lazy[] } | { readonly read: number[] } {
    const cursor: Cursor = { depth: 0, state: 0 };
    const lazy: Lazy[] = [];
    const unread: number[] = [];
    let json = "";
    let member = 0;
    let open: Open | undefined;
    const walk = (part: number): void => {
      const body = held.get(part);
      if (body === undefined) throw missing();
      if ("text" in body) {
        for (const char of body.text) {
          const level = step(cursor, char);
          json += char;
          if (level === undefined) continue;
          if (char === "," && level === 1) member = json.length;
          else if ((char === "{" || char === "[") && level === 0) member = json.length;
          else if (kind.kind === "map" && (char === "{" || char === "[") && level === 1) {
            const key = json.slice(member, json.length - 1);
            const parsed: unknown = JSON.parse(key.slice(0, key.lastIndexOf(":")));
            if (typeof parsed !== "string") throw missing();
            open = { at: json.length - 1, key: parsed, list: char === "[", lazy: false };
          } else if ((char === "}" || char === "]") && level === 1) {
            if (open?.lazy === true) {
              json = `${json.slice(0, open.at)}null`;
              lazy.push({ at: `/${pointerPart(open.key)}`, list: open.list });
            }
            open = undefined;
          }
        }
        return;
      }
      for (const [index, child] of body.parts.entries()) {
        const shape = SHAPE * index + 4 * cursor.state;
        if (passed.has(child)) {
          const nested = open === undefined ? undefined : Schema.field(kind, open.key)?.kind;
          const list = nested === "list" || nested === "tree" || nested === "set";
          if (open !== undefined && (list || nested === "map") && open.list === list)
            open.lazy = true;
          else unread.push(child);
          cursor.state = read(body.shapes, shape);
          cursor.depth += read(body.shapes, shape + 1);
        } else walk(child);
      }
    };
    walk(0);
    return unread.length > 0 ? { read: unread } : { json, lazy };
  }

  /** Read every stored node this rope has not, in one range. */
  async load(): Promise<void> {
    if (this.#whole) return;
    for (const node of await this.db
      .query("rendered")
      .withIndex("by_ref_and_part", (q) => q.eq("ref", this.ref))
      .collect())
      if (!this.#slots.has(node.part) && !this.#gone.has(node.part))
        this.#slots.set(node.part, Rope.#stored(node));
    this.#whole = true;
  }

  /** The whole string, every node read. */
  async value(): Promise<string> {
    await this.load();
    return Rope.join((part) => this.#slots.get(part)?.body);
  }

  /**
   * Apply a field's edits (`Field.edits`), each found in the value as it stands before any of them:
   * the members it names by their commas, along the paths the nodes' shapes pick.
   */
  async render(edits: readonly Spliced[]): Promise<void> {
    const splices: Splice[] = [];
    for (const edit of edits) splices.push(await Rope.splice(edit, this));
    splices.sort((a, b) => a.at - b.at);
    await this.apply(splices);
  }

  /** Where `edit` splices the text `members` holds, each place found in the text before any edit. */
  static async splice(this: void, edit: Spliced, members: Members): Promise<Splice> {
    const last = edit.path.length - 1;
    const start = async (path: readonly number[]): Promise<number> => {
      let at = 0;
      for (const [depth, index] of path.entries()) at = await members.valued(at, depth + 1, index);
      return at;
    };
    if ("value" in edit) {
      if (last < 0) return { at: 0, del: await members.count(), text: edit.value };
      const container = await start(edit.path.slice(0, last));
      const at = await members.valued(container, edit.path.length, read(edit.path, last));
      const end = await members.closing(at, edit.path.length);
      return { at, del: end - at, text: edit.value };
    }
    const container = await start(edit.path);
    const level = edit.path.length + 1;
    const from = await members.member(container, level, edit.from);
    const to = await members.member(container, level, edit.to);
    const join = edit.members.join(",");
    const some = edit.members.length > 0;
    if (!to.end) return { at: from.at, del: to.at - from.at, text: some ? `${join},` : "" };
    if (edit.from === 0) return { at: from.at, del: to.at - from.at, text: join };
    if (from.end) return { at: to.at, del: 0, text: some ? `,${join}` : "" };
    return { at: from.at - 1, del: to.at - from.at + 1, text: some ? `,${join}` : "" };
  }

  async valued(container: number, level: number, index: number): Promise<number> {
    const member = await this.member(container, level, index);
    if ((await this.#find(container, { kind: "char" })).char !== "{") return member.at;
    return (await this.#find(member.at, { kind: "colon" })).at + 1;
  }

  async closing(at: number, level: number): Promise<number> {
    return (await this.#find(at, { kind: "level", level, k: 1 })).at;
  }

  async member(
    container: number,
    level: number,
    index: number,
  ): Promise<{ readonly at: number; readonly end: boolean }> {
    if (index === 0) {
      const next = await this.#find(container + 1, { kind: "char" });
      return { at: container + 1, end: next.char === "]" || next.char === "}" };
    }
    const found = await this.#find(container + 1, { kind: "level", level, k: index });
    return found.char === "," ? { at: found.at + 1, end: false } : { at: found.at, end: true };
  }

  /** The first character at or past scalar `from` that `want` names. */
  async #find(from: number, want: Want): Promise<Found> {
    const found = await this.#scan(0, 0, { depth: 0, state: 0 }, from, want);
    if (found === undefined)
      throw new EmbeddedInvariantError("sequencer: a rendered edit past its value");
    return found;
  }

  /**
   * Scan `part`, which starts at scalar `base` with `cursor` where the scan stands, for what `want`
   * names at or past `from`; passed over whole, `cursor` stands past it.
   */
  async #scan(
    part: number,
    base: number,
    cursor: Cursor,
    from: number,
    want: Want,
  ): Promise<Found | undefined> {
    const body = (await this.#slot(part)).body;
    let at = base;
    if ("text" in body) {
      for (const char of body.text) {
        const state = cursor.state;
        const level = step(cursor, char);
        if (at >= from && hit(want, state, char, level)) return { at, char };
        at++;
      }
      return undefined;
    }
    for (const [index, child] of body.parts.entries()) {
      const n = read(body.counts, index);
      const shape = SHAPE * index + 4 * cursor.state;
      const least = read(body.shapes, shape + 2);
      const level = least >= NONE ? NONE : cursor.depth + least;
      const commas = read(body.shapes, shape + 3);
      const passed =
        at + n <= from ||
        (at >= from &&
          want.kind === "level" &&
          (level > want.level || (level === want.level && commas < want.k)));
      if (!passed) {
        const found = await this.#scan(child, at, cursor, from, want);
        if (found !== undefined) return found;
      } else {
        if (at >= from && want.kind === "level" && level === want.level) want.k -= commas;
        cursor.state = read(body.shapes, shape);
        cursor.depth += read(body.shapes, shape + 1);
      }
      at += n;
    }
    return undefined;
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

  /**
   * Write the nodes below the root the splices changed and delete those they took out: what that
   * adds to the nodes stored, less what it takes out, and the root its head holds ({@link RootLaw}).
   */
  async write(): Promise<{ readonly count: Count; readonly root: Root }> {
    let rows = 0;
    let bytes = 0;
    const writes: Promise<unknown>[] = [...this.#gone.values()].map(({ id, size }) => {
      rows -= 1;
      bytes -= size;
      return this.db.delete(id);
    });
    let root: Root = {};
    for (const [part, slot] of this.#slots) {
      if (part === 0) {
        root = {
          ...(this.#next > 1 ? { next: this.#next } : {}),
          ...(this.json ? { json: true } : {}),
          ...Rope.#fields(slot.body),
        };
        bytes += Store.size(root) - slot.size;
        continue;
      }
      if (!slot.dirty) continue;
      const doc = { ...this.place, part, ref: this.ref, ...Rope.#fields(slot.body) };
      bytes += Store.size(doc) - slot.size;
      if (slot.id === undefined) rows += 1;
      writes.push(
        slot.id === undefined ? this.db.insert("rendered", doc) : this.db.replace(slot.id, doc),
      );
    }
    await Promise.all(writes);
    return { count: { rows, bytes }, root };
  }

  static #fields(this: void, body: Body): Root {
    return "text" in body
      ? { text: body.text }
      : { parts: [...body.parts], counts: [...body.counts], shapes: [...body.shapes] };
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
    const entries = Rope.#entries(body);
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
      const leaf = text.slice(from, to);
      this.#put(target, { text: leaf });
      out.push({ part: target, n: size, shape: shaped(leaf) });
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
      this.#put(target, Rope.#inner(group));
      out.push({
        part: target,
        n: group.reduce((sum, e) => sum + e.n, 0),
        shape: group.reduce<readonly number[]>((shape, e) => composed(shape, e.shape), EMPTY),
      });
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
      let level = entries.map((entry) => (entry.part === 0 ? { ...entry, part: moved } : entry));
      while (level.length > FAN) level = this.#inners(this.#next++, level);
      this.#put(0, Rope.#inner(level));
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
    if (slot?.id !== undefined) this.#gone.set(part, { id: slot.id, size: slot.size });
  }

  #put(part: number, body: Body): void {
    const slot = this.#slots.get(part);
    if (slot === undefined) this.#slots.set(part, { id: undefined, size: 0, body, dirty: true });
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
    if (node === null) throw missing();
    return node;
  }

  static #stored(this: void, node: Node): Slot {
    return { id: node._id, size: Store.size(node), body: Rope.body(node), dirty: false };
  }

  static #entries(this: void, body: Exclude<Body, { text: string }>): Entry[] {
    return body.parts.map((part, at): Entry => ({
      part,
      n: read(body.counts, at),
      shape: body.shapes.slice(SHAPE * at, SHAPE * (at + 1)),
    }));
  }

  static #inner(this: void, entries: readonly Entry[]): Body {
    return {
      parts: entries.map((e) => e.part),
      counts: entries.map((e) => e.n),
      shapes: entries.flatMap((e) => e.shape),
    };
  }
}
