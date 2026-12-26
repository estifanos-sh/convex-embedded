/**
 * The TypeScript half of the kinds' parity through a field's render and diff
 * (`bench/merge/src/merge/chunk/kinds.rs` is the Rust half, the same harness): a deployment
 * holding one field of each kind as its containers (a root, and an object's nested text, rich text,
 * list and tree each a container of its own, and each item's text and rich text in a list of texts
 * and a tree of notes, and the list or tree each item of a list holds,
 * docs/spec/fields/kinds.yaml, Composed), and writers
 * that each round read the field's value, change it as an application would and write it whole:
 * `Fold.diff` against the round's views, rows read back from their bytes, then every container
 * folded in a shuffled commit order, the field rendered through each fold's view after every record
 * (`Fold.view`), the last such render the one after its finish. A lone writer's every write must
 * render back as it was written, its marks painted and its new items' `_id`s aside; with more
 * writers the digest of every render, row and chunk must match the Rust core's, line for line.
 */
import type { Value } from "convex/values";

import { EmbeddedInvariantError, errorMessage } from "../../src/lib/error";
import { Writer as Bytes } from "../../src/lib/writer";
import { Correction } from "../../src/component/chunked/correction";
import { Draft, type Stood } from "../../src/component/chunked/draft";
import { Chunk } from "../../src/sequence/chunk/codec";
import {
  type Address,
  type Bound,
  type Content,
  type Chunks,
  type Edited,
  Fold,
  type Next,
  type View,
  type Views,
} from "../../src/sequence/chunk/fold";
import { ItemId } from "../../src/sequence/chunk/items";
import { Index } from "../../src/sequence/chunk/index";
import { Ids } from "../../src/sequence/chunk/ids";
import { type Inc } from "../../src/sequence/chunk/key";
import { Author } from "../../src/sequence/chunk/author";
import { listIndex } from "../../src/sequence/chunk/list";
import { KeyMaps } from "../../src/sequence/chunk/keymaps";
import { type Op, Row } from "../../src/sequence/chunk/op";
import { Router } from "../../src/sequence/chunk/router";
import { Directory } from "../../src/sequence/chunk/shelves";
import { Slots } from "../../src/sequence/chunk/slots";
import { Text } from "../../src/sequence/chunk/text";
import { compareScalars, countScalars } from "../../src/sequence/chunk/scalars";
import { Valued } from "../../src/sequence/chunk/valued";
import { Values as MarkValues } from "../../src/sequence/chunk/values";
import { type Kind, fieldKind } from "../../src/sequence/schema";
import {
  compareStrings,
  equalValues,
  valueField,
  valueItems,
  valueObject,
  valueText,
} from "../../src/sequence/values";
import { Random, TIE } from "./chunk";
import { Tie } from "../../src/sequence/chunk/tie";
import { DEPLOYMENT, fnv, hex } from "./chunklists";
import { Nested } from "./nested";
import type { Keeps } from "../../../../docs/spec/fields/log.yaml";

/** Small, so chunks re-key and split and keyed chunks split. */
const BOUND: Bound = { bytes: 160, chars: 24, runs: Fold.RUNS };

/** The tallest tree the gate writes at a document's top key. */
const LEVELS = 7;

const ALPHABET = ["a", "b", "c", "é", "😀"] as const;

const OBJECT: Kind = { kind: "map", fields: [] };

type Name =
  | "text"
  | "rich"
  | "list"
  | "values"
  | "tree"
  | "object"
  | "texts"
  | "notes"
  | "sublists"
  | "subtrees";

const kindOf = (name: Name): Kind => {
  switch (name) {
    case "text":
      return { kind: "text" };
    case "rich":
      return { kind: "rich" };
    case "list":
      return { kind: "list", item: OBJECT };
    case "values":
      return { kind: "list", item: { kind: "value" } };
    case "tree":
      return { kind: "tree", item: OBJECT };
    case "object":
      return {
        kind: "map",
        fields: [
          ["body", { kind: "rich" }],
          ["items", { kind: "list", item: OBJECT }],
          [
            "meta",
            {
              kind: "map",
              fields: [
                ["note", { kind: "text" }],
                ["votes", { kind: "count" }],
              ],
            },
          ],
          ["n", { kind: "count" }],
          ["outline", { kind: "tree", item: OBJECT }],
          ["tags", { kind: "set" }],
          ["title", { kind: "text" }],
        ],
      };
    case "texts":
      return { kind: "list", item: { kind: "map", fields: [["t", { kind: "text" }]] } };
    case "notes":
      return {
        kind: "tree",
        item: {
          kind: "map",
          fields: [
            ["body", { kind: "rich" }],
            ["t", { kind: "text" }],
          ],
        },
      };
    case "sublists":
      return {
        kind: "list",
        item: { kind: "map", fields: [["sub", { kind: "list", item: OBJECT }]] },
      };
    case "subtrees":
      return {
        kind: "list",
        item: {
          kind: "map",
          fields: [["o", { kind: "map", fields: [["tree", { kind: "tree", item: OBJECT }]] }]],
        },
      };
  }
};

interface Config {
  readonly name: Name;
  readonly writers: number;
  readonly rounds: number;
}

const NAMES: readonly Name[] = [
  "text",
  "rich",
  "list",
  "values",
  "tree",
  "object",
  "texts",
  "notes",
  "sublists",
  "subtrees",
];

const CONFIGS: readonly Config[] = NAMES.flatMap((name) => [
  { name, writers: 1, rounds: 30 },
  { name, writers: 4, rounds: 20 },
  { name, writers: 16, rounds: 8 },
]);

const encoded = (value: Value): Uint8Array => {
  const out = new Bytes();
  out.value(value);
  return out.finish();
};

const same = (a: Uint8Array, b: Uint8Array): boolean =>
  a.length === b.length && a.every((byte, at) => byte === b[at]);

/** The kind at an address, an item's segment (`$` and its id) stepping into its list's or tree's
 * item. */
const kindAt = (kind: Kind, address: Address): Kind => {
  let at: Kind | undefined = kind;
  for (const key of address)
    at =
      at === undefined
        ? undefined
        : key.startsWith("$")
          ? at.kind === "list" || at.kind === "tree"
            ? at.item
            : undefined
          : fieldKind(at, key);
  if (at === undefined) throw new EmbeddedInvariantError("kinds: an address its kind lacks");
  return at;
};

const fields = (value: Value | undefined): Record<string, Value> => {
  const out: Record<string, Value> = {};
  for (const [key, held] of Object.entries(valueObject(value) ?? {}))
    if (held !== undefined) out[key] = held;
  return out;
};

const copy = (value: Value): Value => {
  if (Array.isArray(value)) return value.map(copy);
  const object = valueObject(value);
  if (object === undefined) return value;
  const out: Record<string, Value> = {};
  for (const [key, held] of Object.entries(object)) if (held !== undefined) out[key] = copy(held);
  return out;
};

class Store implements Chunks {
  readonly chunks = new Map<Inc, Chunk>();
  readonly shelves = new Map<Inc, Ids>();
  readonly slotted = new Map<Inc, Slots>();
  readonly valued = new Map<Inc, MarkValues>();

  read(inc: Inc): Chunk {
    const chunk = this.chunks.get(inc);
    if (chunk === undefined) throw new EmbeddedInvariantError(`kinds: chunk ${inc}`);
    return chunk;
  }

  ids(number: Inc): Ids {
    const ids = this.shelves.get(number);
    if (ids === undefined) throw new EmbeddedInvariantError(`kinds: index chunk ${number}`);
    return ids;
  }

  slots(number: Inc): Slots {
    const slots = this.slotted.get(number);
    if (slots === undefined) throw new EmbeddedInvariantError(`kinds: keyed chunk ${number}`);
    return slots;
  }

  values(number: Inc): MarkValues {
    const values = this.valued.get(number);
    if (values === undefined) throw new EmbeddedInvariantError(`kinds: value chunk ${number}`);
    return values;
  }
}

/** One container of the field on the deployment. */
class Container {
  router: Router;
  index = new Index();
  directory = Directory.empty(1);
  valued = new Valued();
  readonly store = new Store();
  readonly maps = new KeyMaps();
  readonly next: Next = { inc: 1 };
  version = 1;
  /** Records an op of which did not take effect whole ({@link Keeps}). */
  partial = 0;

  constructor(readonly kind: Kind) {
    const content = new Fold(kind).content;
    this.router = new Router(content === "keyed" ? [] : [{ inc: 1, version: 0, chars: 0 }]);
    if (content === "text") this.store.chunks.set(1, new Chunk(1, new Text()));
    else if (content === "marks") {
      this.store.chunks.set(1, new Chunk(1, new Text()));
      this.next.inc += 1;
      this.valued = Valued.empty(this.next.inc);
      this.store.valued.set(this.next.inc, new MarkValues(this.next.inc));
    } else if (content === "list" || content === "tree") {
      this.store.chunks.set(1, Chunk.list(1, new Text(), []));
      const [index, ids] = listIndex([], BOUND, this.next, 0, new ItemId(DEPLOYMENT, 0));
      this.index = index;
      for (const each of ids) this.store.shelves.set(each.number, each);
    } else this.store.slotted.set(1, new Slots(1, []));
  }

  view(): View {
    return {
      router: this.router,
      maps: this.maps,
      chunks: this.router.entries.flatMap((entry) => this.store.chunks.get(entry.inc) ?? []),
      ids: this.index.shelves.flatMap((shelf) => this.store.shelves.get(shelf.number) ?? []),
      slots: this.directory.shelves.flatMap((shelf) => this.store.slotted.get(shelf.number) ?? []),
      values: this.valued.shelves.flatMap((shelf) => this.store.valued.get(shelf.number) ?? []),
    };
  }

  /** Folds `records`, the field rendered through the fold's view after each, `shown` on it;
   * answers the last such render. */
  fold(
    records: readonly (readonly [number, readonly Op[]])[],
    shown: (view: View) => Uint8Array,
    beside: readonly Container[],
  ): Uint8Array | undefined {
    const keyed = this.content === "keyed";
    const draft = this.#open();
    const others = beside.map((each) => ({ draft: each.#open(), own: each.next.inc }));
    const parts = [...others, { draft, own: undefined }];
    let last: Uint8Array | undefined;
    for (const [own, ops] of records) {
      const write = { own, rank: undefined, judge: "none", limit: undefined } as const;
      const changes = [{ draft, holders: [], ops }];
      const { ran, moved } = Draft.write({
        parts,
        writes: [{ ...write, changes }],
        bytes: 0,
        text: false,
        finish: undefined,
      });
      for (const document of moved.get(draft) ?? []) this.#stand(document);
      if (ran[0]?.whole !== true) this.partial += 1;
      last = shown(draft.view());
    }
    const { next } = Draft.write({
      parts,
      writes: [],
      bytes: 0,
      text: false,
      finish: { bound: BOUND, version: this.version, next: this.next.inc },
    });
    const folded = draft.finished ?? draft.unmoved;
    this.next.inc = next ?? this.next.inc;
    for (const number of folded.applied.dropped) this.store.valued.delete(number);
    for (const values of folded.applied.written) this.store.valued.set(values.number, values);
    this.valued = folded.valued;
    for (const chunk of folded.chunks) this.store.chunks.set(chunk.inc, chunk);
    for (const map of folded.maps) {
      this.store.chunks.delete(map.inc);
      this.maps.insert(map);
    }
    for (const ids of folded.ids) this.store.shelves.set(ids.number, ids);
    for (const slots of folded.slots) this.store.slotted.set(slots.number, slots);
    this.index = folded.index ?? this.index;
    this.directory = folded.directory ?? this.directory;
    if (!keyed) this.router = folded.router;
    this.version += 1;
    return last;
  }

  get content(): Content {
    return new Fold(this.kind).content;
  }

  #open(): Draft {
    return new Draft(
      this.kind,
      this.content === "keyed" ? new Router([]) : this.router.clone(),
      this.maps,
      this.store,
      this.index.clone(),
      this.directory.clone(),
      this.valued.clone(),
    );
  }

  #stand({ number, payload, bytes }: Stood): void {
    const listed = this.content === "list" || this.content === "tree";
    if (payload === "ids") this.store.shelves.set(number, Ids.decode(bytes, number));
    else if (payload === "chunk")
      this.store.chunks.set(
        number,
        listed ? Chunk.decodeList(bytes, number) : Chunk.decode(bytes, number),
      );
    else if (this.content === "marks")
      this.store.valued.set(number, MarkValues.decode(bytes, number));
    else this.store.slotted.set(number, Slots.decode(bytes, number));
  }

  /** The router's, the indexes' and every chunk's bytes, FNV-1a; answers the chunk bytes. */
  digest(hash: { value: number }): number {
    const view = this.view();
    const out = new Bytes();
    this.router.write(out);
    hash.value = fnv(hash.value, out.finish());
    let bytes = 0;
    const parts = [
      ...view.chunks.map((chunk) => chunk.encode()),
      ...view.ids.map((ids) => ids.encode()),
      ...view.slots.map((slots) => slots.encode()),
      ...view.values.map((values) => values.encode()),
    ];
    for (const part of parts) {
      bytes += part.length;
      hash.value = fnv(hash.value, part);
    }
    return bytes;
  }
}

const itemized = (address: Address): boolean => address.some((key) => key.startsWith("$"));

/** The field: a container an address, in `Fold.addresses` order, then each item's containers in
 * the order its list's or tree's renders made them; and an empty text, rich text, list and tree,
 * which an item put by a record not folded yet reads as its containers. */
class Field implements Views {
  readonly containers = new Map<string, [Address, Container]>();
  readonly #blank: readonly [Container, Container, Container, Container] = [
    new Container({ kind: "text" }),
    new Container({ kind: "rich" }),
    new Container({ kind: "list", item: OBJECT }),
    new Container({ kind: "tree", item: OBJECT }),
  ];

  constructor(readonly kind: Kind) {
    for (const address of new Fold(kind).addresses)
      this.containers.set(address.join("\u0000"), [address, new Container(kindAt(kind, address))]);
  }

  view(address: Address): View {
    const container = this.containers.get(address.join("\u0000"))?.[1];
    if (container !== undefined) return container.view();
    if (itemized(address)) {
      const inner = kindAt(this.kind, address).kind;
      if (inner === "text") return this.#blank[0].view();
      if (inner === "rich") return this.#blank[1].view();
      if (inner === "list") return this.#blank[2].view();
      if (inner === "tree") return this.#blank[3].view();
    }
    throw new EmbeddedInvariantError("kinds: a container it lacks");
  }

  /** Each standing item's containers held, in its list's or tree's render order, and every
   * dropped item's let go (docs/spec/fields/kinds.yaml, Composed). */
  sync(): void {
    const now = this.render();
    const wanted: Address[] = [];
    for (const address of new Fold(this.kind).addresses) {
      const at = kindAt(this.kind, address);
      if (at.kind !== "list" && at.kind !== "tree") continue;
      const contained = new Fold(at.item).contained;
      if (contained.length === 0) continue;
      for (const each of valueItems(Fold.reached(now, address))) {
        const id = valueField(each, "_id");
        if (typeof id !== "string")
          throw new EmbeddedInvariantError("kinds: an item rendered without its _id");
        for (const path of contained) wanted.push([...address, `$${id}`, ...path]);
      }
    }
    const keys = new Set(wanted.map((address) => address.join("\u0000")));
    for (const [key, [address]] of this.containers)
      if (itemized(address) && !keys.has(key)) this.containers.delete(key);
    for (const address of wanted) {
      const key = address.join("\u0000");
      if (!this.containers.has(key))
        this.containers.set(key, [address, new Container(kindAt(this.kind, address))]);
    }
  }

  render(): Value {
    return new Fold(this.kind).render(this);
  }

  /** The field rendered with the container at `key` read through `view`. */
  through(key: string, view: View): Value {
    return new Fold(this.kind).render({
      view: (address) => (address.join("\u0000") === key ? view : this.view(address)),
    });
  }
}

/** A text with one run of chars deleted or inserted. */
/** Where a text's edit moved the chars after it: `n` chars inserted at `at`, or removed from it. */
interface Shift {
  readonly kind: "inserted" | "removed";
  readonly at: number;
  readonly n: number;
}

/** Where char boundary `at` stands after `shift`, a mark's `to` when `end`: an insert at a mark's
 * start goes before it, one inside it extends it, one at its end stays outside. */
const moved = (shift: Shift, at: number, end: boolean): number => {
  if (shift.kind === "inserted")
    return at > shift.at || (at === shift.at && !end) ? at + shift.n : at;
  if (at <= shift.at) return at;
  return at <= shift.at + shift.n ? shift.at : at - shift.n;
};

/** A text with one run of chars deleted or inserted, and where the edit moved the rest. */
const shifted = (random: Random, text: string): [string, Shift] => {
  const chars = Array.from(text);
  if (chars.length > 0 && random.next() < 0.3) {
    const at = random.below(chars.length);
    const n = 1 + random.below(Math.min(4, chars.length - at));
    chars.splice(at, n);
    return [chars.join(""), { kind: "removed", at, n }];
  }
  const at = random.below(chars.length + 1);
  const n = 1 + random.below(3);
  const added: string[] = [];
  for (let k = 0; k < n; k++) added.push(ALPHABET[random.below(ALPHABET.length)] ?? "a");
  chars.splice(at, 0, ...added);
  return [chars.join(""), { kind: "inserted", at, n }];
};

/** A text with one run of chars deleted or inserted. */
const edited = (random: Random, text: string): string => shifted(random, text)[0];

/** A rich text edited, its marks moved with the chars they cover, one maybe dropped and one maybe
 * added. */
const enriched = (random: Random, value: Value | undefined): Value => {
  const [text, shift] = shifted(random, valueText(valueField(value, "text")));
  const chars = countScalars(text);
  const marks: Value[] = [];
  for (const mark of valueItems(valueField(value, "marks"))) {
    const from = moved(shift, Number(valueField(mark, "from")), false);
    const to = Math.min(moved(shift, Number(valueField(mark, "to")), true), chars);
    if (from < to)
      marks.push({
        from,
        key: valueField(mark, "key") ?? "",
        to,
        value: valueField(mark, "value") ?? null,
      });
  }
  if (marks.length > 0 && random.next() < 0.2) marks.splice(random.below(marks.length), 1);
  if (random.next() < 0.4) {
    const from = random.below(chars + 1);
    const to = from + random.below(chars - from + 1);
    const key = random.below(2) === 0 ? "b" : "i";
    const mark = [null, 1, 2][random.below(3)] ?? null;
    if (from < to) marks.push({ from, key, to, value: mark });
  }
  return { marks, text };
};

/** A list of objects with one item put, dropped, moved or set. */
const listed = (random: Random, value: Value | undefined, fresh: () => number): Value => {
  const out = [...valueItems(value)];
  const r = random.next();
  if (out.length === 0 || r < 0.35)
    out.splice(random.below(out.length + 1), 0, { a: 0, n: fresh() });
  else if (r < 0.55) out.splice(random.below(out.length), 1);
  else if (r < 0.8) {
    const [moved] = out.splice(random.below(out.length), 1);
    out.splice(random.below(out.length + 1), 0, moved ?? null);
  } else {
    const at = random.below(out.length);
    out[at] = { ...fields(out[at]), a: random.below(5) };
  }
  return out;
};

/** A list of plain values, some held twice, with one put, dropped, moved or replaced. */
const valued = (random: Random, value: Value | undefined): Value => {
  const out = [...valueItems(value)];
  const r = random.next();
  if (out.length === 0 || r < 0.35) out.splice(random.below(out.length + 1), 0, random.below(6));
  else if (r < 0.55) out.splice(random.below(out.length), 1);
  else if (r < 0.8) {
    const [moved] = out.splice(random.below(out.length), 1);
    out.splice(random.below(out.length + 1), 0, moved ?? null);
  } else out[random.below(out.length)] = random.below(6);
  return out;
};

/** Every node's path in pre-order, each a step a level. */
const paths = (nodes: readonly Value[], prefix: number[], out: number[][]): number[][] => {
  nodes.forEach((node, at) => {
    const path = [...prefix, at];
    out.push(path);
    paths(valueItems(valueField(node, "children")), path, out);
  });
  return out;
};

const height = (node: Value): number =>
  1 + Math.max(0, ...valueItems(valueField(node, "children")).map(height));

/** The sibling array a path's node holds its children in, the roots for none. */
const siblings = (roots: Value[], path: readonly number[]): Value[] => {
  let at = roots;
  for (const step of path) {
    const node = at[step];
    const children = valueField(node, "children");
    if (!Array.isArray(children)) throw new EmbeddedInvariantError("kinds: a node's children");
    at = children;
  }
  return at;
};

/** `node` put under a parent the tree's `levels` leave room for, at a random place. */
const hung = (random: Random, roots: Value[], node: Value, levels: number): void => {
  const room = paths(roots, [], []).filter((path) => path.length + height(node) <= levels);
  const pick = random.below(room.length + 1);
  const under = siblings(roots, pick === 0 ? [] : (room[pick - 1] ?? []));
  under.splice(random.below(under.length + 1), 0, node);
};

/** A tree with one node put, dropped, moved or set. */
const treed = (
  random: Random,
  value: Value | undefined,
  levels: number,
  fresh: () => number,
): Value => {
  const roots = valueItems(Nested.outline(copy(value ?? []))).slice();
  const all = paths(roots, [], []);
  const r = random.next();
  if (all.length === 0 || r < 0.35) {
    hung(random, roots, { a: 0, children: [], n: fresh() }, levels);
    return Nested.flat(roots);
  }
  const path = all[random.below(all.length)] ?? [];
  const under = siblings(roots, path.slice(0, -1));
  const at = path[path.length - 1] ?? 0;
  if (r < 0.55) under.splice(at, 1);
  else if (r < 0.8) {
    const [node] = under.splice(at, 1);
    hung(random, roots, node ?? null, levels);
  } else under[at] = { ...fields(under[at]), a: random.below(5) };
  return Nested.flat(roots);
};

/** An object with one of its keys changed, a nested container's key omitted or written again. */
const changed = (random: Random, value: Value, fresh: () => number): Value => {
  const out = fields(value);
  const r = random.next();
  if (r < 0.1) {
    if (out.title === undefined) out.title = "";
    else delete out.title;
  } else if (r < 0.25) out.title = edited(random, valueText(out.title));
  else if (r < 0.4) out.body = enriched(random, out.body);
  else if (r < 0.55) out.items = listed(random, out.items, fresh);
  else if (r < 0.7) out.outline = treed(random, out.outline, LEVELS - 1, fresh);
  else if (r < 0.8) out.n = (typeof out.n === "number" ? out.n : 0) + random.below(3) - 1;
  else if (r < 0.9) {
    const member = ["x", "y", "z"][random.below(3)] ?? "x";
    const tags = valueItems(out.tags).filter((tag): tag is string => typeof tag === "string");
    out.tags = tags.includes(member)
      ? tags.filter((tag) => tag !== member)
      : [...tags, member].sort(compareStrings);
  } else if (out.meta === undefined) out.meta = { note: "", votes: 0 };
  else if (random.next() < 0.3) delete out.meta;
  else {
    const meta = fields(out.meta);
    out.meta = {
      note: edited(random, valueText(meta.note)),
      votes: (typeof meta.votes === "number" ? meta.votes : 0) + 1,
    };
  }
  return out;
};

/** A list of items each holding a container, with one item put, dropped, moved or its container
 * edited by `change`, which also fills a new item's. */
const housed = (
  random: Random,
  value: Value | undefined,
  change: (item: Record<string, Value>) => Value,
): Value => {
  const out = [...valueItems(value)];
  const r = random.next();
  if (out.length === 0 || r < 0.3) {
    const at = random.below(out.length + 1);
    out.splice(at, 0, change({}));
  } else if (r < 0.45) out.splice(random.below(out.length), 1);
  else if (r < 0.6) {
    const [moved] = out.splice(random.below(out.length), 1);
    out.splice(random.below(out.length + 1), 0, moved ?? null);
  } else {
    const at = random.below(out.length);
    out[at] = change(fields(out[at]));
  }
  return out;
};

const write = (name: Name, random: Random, value: Value, fresh: () => number): Value => {
  switch (name) {
    case "text":
      return edited(random, valueText(value));
    case "rich":
      return enriched(random, value);
    case "list":
      return listed(random, value, fresh);
    case "values":
      return valued(random, value);
    case "tree":
      return treed(random, value, LEVELS, fresh);
    case "object":
      return changed(random, value, fresh);
    case "texts":
      return texted(random, value);
    case "notes":
      return noted(random, value);
    case "sublists":
      return housed(random, value, (item) => ({
        ...item,
        sub: listed(random, item.sub, fresh),
      }));
    case "subtrees":
      return housed(random, value, (item) => {
        const o = fields(item.o);
        return { ...item, o: { ...o, tree: treed(random, o.tree, LEVELS - 3, fresh) } };
      });
  }
};

/** A rich text's marks painted per char, the latest over an earlier, as maximal runs by `from`,
 * then key. */
const painted = (value: Value): Value => {
  const text = valueText(valueField(value, "text"));
  const chars = countScalars(text);
  const keyed = new Map<string, (Value | undefined)[]>();
  for (const mark of valueItems(valueField(value, "marks"))) {
    const key = valueText(valueField(mark, "key"));
    let held = keyed.get(key);
    if (held === undefined) keyed.set(key, (held = Array.from({ length: chars }, () => undefined)));
    const to = Math.min(Number(valueField(mark, "to")), chars);
    for (let at = Number(valueField(mark, "from")); at < to; at++)
      held[at] = valueField(mark, "value") ?? null;
  }
  const marks: { from: number; key: string; to: number; value: Value }[] = [];
  for (const [key, held] of keyed) {
    let at = 0;
    while (at < chars) {
      const mark = held[at];
      let end = at + 1;
      while (end < chars && equalValues(held[end], mark)) end += 1;
      if (mark !== undefined) marks.push({ from: at, key, to: end, value: mark });
      at = end;
    }
  }
  marks.sort((a, b) => a.from - b.from || compareScalars(a.key, b.key));
  return { marks, text };
};

/** A text edited, now and then grown past a chunk, so that an item's text re-keys. */
const grown = (random: Random, text: string): string => {
  const out = edited(random, text);
  if (random.next() >= 0.2) return out;
  return out + (ALPHABET[random.below(ALPHABET.length)] ?? "a").repeat(BOUND.chars);
};

/** A list of texts with one item put, dropped, moved or its text edited. */
const texted = (random: Random, value: Value | undefined): Value => {
  const out = [...valueItems(value)];
  const r = random.next();
  if (out.length === 0 || r < 0.3) {
    const at = random.below(out.length + 1);
    out.splice(at, 0, { t: edited(random, "") });
  } else if (r < 0.45) out.splice(random.below(out.length), 1);
  else if (r < 0.6) {
    const [moved] = out.splice(random.below(out.length), 1);
    out.splice(random.below(out.length + 1), 0, moved ?? null);
  } else {
    const at = random.below(out.length);
    const item = fields(out[at]);
    out[at] = { ...item, t: grown(random, valueText(item.t)) };
  }
  return out;
};

/** A tree of notes with one node put, dropped, moved, or its text or rich body edited. */
const noted = (random: Random, value: Value | undefined): Value => {
  const roots = valueItems(Nested.outline(copy(value ?? []))).slice();
  const all = paths(roots, [], []);
  const r = random.next();
  if (all.length === 0 || r < 0.3) {
    const t = edited(random, "");
    const body = enriched(random, undefined);
    hung(random, roots, { body, children: [], t }, LEVELS);
    return Nested.flat(roots);
  }
  const path = all[random.below(all.length)] ?? [];
  const under = siblings(roots, path.slice(0, -1));
  const at = path[path.length - 1] ?? 0;
  if (r < 0.45) under.splice(at, 1);
  else if (r < 0.6) {
    const [node] = under.splice(at, 1);
    hung(random, roots, node ?? null, LEVELS);
  } else if (under[at] !== undefined) {
    const node = fields(under[at]);
    under[at] =
      r < 0.8
        ? { ...node, t: grown(random, valueText(node.t)) }
        : { ...node, body: enriched(random, node.body) };
  }
  return Nested.flat(roots);
};

/** A value as it must render back: its rich texts painted and every `_id` aside. */
const shown = (kind: Kind, value: Value | undefined): Value | undefined => {
  if (value === undefined) return undefined;
  if (kind.kind === "rich") return painted(value);
  if (kind.kind === "map") {
    const out: Record<string, Value> = {};
    for (const [key, held] of Object.entries(fields(value))) {
      const inner = fieldKind(kind, key);
      const each = inner === undefined ? held : shown(inner, held);
      if (each !== undefined) out[key] = each;
    }
    return out;
  }
  if (kind.kind === "list" || kind.kind === "tree") {
    const item = kind.item;
    const strip = (each: Value): Value => {
      const object = valueObject(each);
      if (object === undefined) return each;
      const out: Record<string, Value> = {};
      for (const [key, held] of Object.entries(object)) {
        if (held === undefined || key === "_id") continue;
        const inner = fieldKind(item, key);
        out[key] =
          key === "children"
            ? valueItems(held).map(strip)
            : inner === undefined
              ? held
              : (shown(inner, held) ?? held);
      }
      return out;
    };
    return valueItems(kind.kind === "tree" ? Nested.outline(value) : value).map(strip);
  }
  return value;
};

const search = (config: Config, seeds: number): Record<string, unknown> => {
  const kind = kindOf(config.name);
  const hash = { value: 0x811c9dc5 };
  let [failures, refused, partial, edits, ops, rows, chunks, rendered] = [0, 0, 0, 0, 0, 0, 0, 0];
  let first: string | null = null;
  for (let seed = 1; seed <= seeds; seed++) {
    // The last writer's record folds a round late, so it is keyed before that round's re-keys.
    let late: [number, Edited[], Value][] = [];
    const random = new Random(seed * 7919 + config.writers);
    const field = new Field(kind);
    const counters = Array.from({ length: config.writers }, () => ({ next: 0 }));
    let identity = 0;
    const fresh = (): number => (identity += 1);
    try {
      for (let round = 0; round < config.rounds; round++) {
        const head = field.render();
        const records: [number, Edited[], Value][] = [];
        for (let writer = 0; writer < config.writers; writer++) {
          const written = write(config.name, random, copy(head), fresh);
          const author = Author.device(writer + 1);
          const tie = new Tie(TIE.hi, (TIE.lo ^ (writer + 1)) >>> 0);
          const counter = counters[writer] ?? { next: 0 };
          const edited = new Correction(kind, author, tie).written(field, written, counter);
          edits += 1;
          records.push([writer + 1, edited, written]);
        }
        if (config.writers > 1) {
          const lagging = records.splice(-1);
          records.push(...late);
          late = lagging;
        }
        const order = records.map((_, at) => at);
        for (let at = order.length - 1; at > 0; at--) {
          const swap = random.below(at + 1);
          [order[at], order[swap]] = [order[swap] ?? 0, order[at] ?? 0];
        }
        const fold = (items: boolean): void => {
          for (const [key, [address, container]] of field.containers) {
            if (itemized(address) !== items) continue;
            const folded: [number, Op[]][] = [];
            for (const at of order) {
              const [own, edited] = records[at] ?? [0, []];
              for (const each of edited) {
                if (each.address.join("\u0000") !== key) continue;
                const bytes = new Row(each.ops).encode(Row.OWN, TIE);
                hash.value = fnv(hash.value, bytes);
                rows += bytes.length;
                const again = Row.decode(bytes, Row.OWN, TIE);
                if (!same(again.encode(Row.OWN, TIE), bytes))
                  throw new EmbeddedInvariantError("a row read apart");
                ops += again.ops.length;
                folded.push([own, [...again.ops]]);
              }
            }
            const beside = [...field.containers.values()]
              .map(([, each]) => each)
              .filter((each) => each !== container);
            const shown = (view: View): Uint8Array => {
              const bytes = encoded(field.through(key, view));
              hash.value = fnv(hash.value, bytes);
              return bytes;
            };
            const last = container.fold(folded, shown, beside);
            if (last !== undefined && !same(last, encoded(field.render())))
              throw new EmbeddedInvariantError("a fold's view rendered apart from its finish");
          }
        };
        fold(false);
        field.sync();
        fold(true);
        const now = field.render();
        const bytes = encoded(now);
        rendered += bytes.length;
        hash.value = fnv(hash.value, bytes);
        if (config.writers === 1) {
          const written = records[0]?.[2] ?? null;
          const [want, got] = [shown(kind, written), shown(kind, now)];
          if (want === undefined || got === undefined || !same(encoded(want), encoded(got))) {
            failures += 1;
            first ??= `seed ${seed} round ${round}: wrote ${JSON.stringify(want)}, rendered ${JSON.stringify(got)}`;
            break;
          }
        }
      }
    } catch (error) {
      failures += 1;
      first ??= `seed ${seed}: ${errorMessage(error)}`;
      continue;
    }
    for (const [, container] of field.containers.values()) {
      chunks += container.digest(hash);
      partial += container.partial;
    }
  }
  return {
    kinds: config.name,
    writers: config.writers,
    rounds: config.rounds,
    seeds,
    edits,
    ops,
    refused,
    partial,
    rowBytes: rows,
    renderBytes: rendered,
    chunkBytes: chunks,
    digest: hex(hash.value),
    failures,
    first,
  };
};

export class Kinds {
  /** Prints a line a config; false when a lone writer's write rendered apart or a run threw. */
  static run(this: void, seeds: number): boolean {
    let failed = 0;
    for (const config of CONFIGS) {
      const line = search(config, seeds);
      failed += Number(line.failures);
      process.stdout.write(`${JSON.stringify(line)}\n`);
    }
    return failed === 0;
  }
}
