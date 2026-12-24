/**
 * The TypeScript half of the ahead case (`bench/merge/src/merge/chunk/ahead.rs` is the Rust
 * half): a session's return folded by hand in a text, a list and a tree, ahead deletes, drops and
 * moves before the rows that place what they name, a re-key between, then those rows
 * ({@link Ahead}). Every line must match the Rust core's.
 */
import { Writer as Bytes } from "../../src/lib/writer";
import { Chunk } from "../../src/sequence/chunk/codec";
import { type Bound, Fold, type Next } from "../../src/sequence/chunk/fold";
import { type Item, ItemId, type Placed } from "../../src/sequence/chunk/items";
import { Index } from "../../src/sequence/chunk/index";
import { Node } from "../../src/sequence/chunk/node";
import { type Run, incElement, offElement } from "../../src/sequence/chunk/key";
import { Author } from "../../src/sequence/chunk/author";
import { listIndex, renderList } from "../../src/sequence/chunk/list";
import { KeyMaps } from "../../src/sequence/chunk/keymaps";
import type { Op } from "../../src/sequence/chunk/op";
import type { Edit } from "../../src/sequence/chunk/edits";
import { Directory } from "../../src/sequence/chunk/shelves";
import { PRINCIPAL, Rank } from "../../src/sequence/chunk/rank";
import { Rank as Order } from "../../src/sequence/room/rank";
import type { Kind } from "../../src/sequence/schema";
import { Router } from "../../src/sequence/chunk/router";
import { Tie } from "../../src/sequence/chunk/tie";
import { type Span, Text } from "../../src/sequence/chunk/text";
import { Seg, textSeg } from "../../src/sequence/chunk/seg";
import { renderTree } from "../../src/sequence/chunk/tree";
import type { Follow } from "../../../../docs/spec/fields/log.yaml";
import type { Ahead } from "../../../../docs/spec/sync/peers.yaml";
import { fnv, hex, Store } from "./chunklists";

const OWN = 1000;
const MEMBER = 2000;
const NONE = Number.MAX_SAFE_INTEGER;

const named = (place: number): Author => Author.device({ named: place });

/** The tie of `writer`, one of `OWN` and `MEMBER`, whichever place names it in a record. */
const tied = (writer: number): Tie => new Tie(0x5eed0000, writer);

const under = (off: number, position: number, [place, writer]: [number, number]): Run => [
  incElement(1),
  offElement(off),
  { kind: "at", position, author: named(place), tie: tied(writer) },
];

const below = (run: Run, off: number, position: number, [place, writer]: [number, number]): Run => [
  ...run,
  offElement(off),
  { kind: "at", position, author: named(place), tie: tied(writer) },
];

const span = (run: Run, off: number, len: number): Span => ({ run, off, len });

const member = (place: number, counter: number): ItemId => new ItemId(named(place), counter);

const seeded = (counter: number): ItemId => new ItemId(Author.deployment(0), counter);

const item = (id: ItemId): Item => ({ id, value: 0 });

const label = (id: ItemId): string => (id.author.who === 0 ? `S${id.counter}` : `M${id.counter}`);

const ahead = (op: Op): Op => ({ kind: "ahead", op, spans: op.spans });

/** The kinds an item declares. */
const HOUSED: Kind = {
  kind: "map",
  fields: [
    ["n", { kind: "count" }],
    ["tags", { kind: "set" }],
  ],
};

const ranked = (principal: number, depth: bigint): Rank =>
  Rank.room(
    new Uint8Array(PRINCIPAL).fill(principal),
    new Order({ successions: 0, removals: 0 }, depth, { account: 0, device: 0 }, 0, 0),
  );

class Field {
  router: Router;
  readonly store = new Store();
  readonly maps = new KeyMaps();
  index = new Index();
  readonly next: Next;
  version = 1;
  readonly bound: Bound;
  kept = 0;
  met = 0;
  /** Whether each record took effect whole ({@link Follow}). */
  readonly whole: boolean[] = [];
  /** Whether each record's rank was kept with it. */
  readonly floored: boolean[] = [];
  readonly kind: Kind;

  constructor(
    readonly content: "text" | "list" | "tree",
    chars: number,
  ) {
    this.kind = content === "text" ? { kind: "text" } : { kind: content, item: HOUSED };
    this.bound = { bytes: NONE, chars, runs: NONE };
    const run: Run = [incElement(1)];
    this.next = { inc: 1 };
    let chunk: Chunk;
    if (content === "text") chunk = new Chunk(1, new Text([textSeg(run, 0, "abcde")]));
    else {
      const keys = new Text([new Seg(run, 0, 4, "")]);
      const entries: Placed[] = [0, 1, 2, 3].map((at) => ({
        id: seeded(at),
        run,
        off: at,
        node: content === "tree" ? new Node(undefined) : undefined,
      }));
      const [made, ids] = listIndex(entries, this.bound, this.next, 0, seeded(0));
      this.index = made;
      for (const each of ids) this.store.shelves.set(each.number, each);
      chunk = Chunk.list(
        1,
        keys,
        [0, 1, 2, 3].map((at) => item(seeded(at))),
      );
    }
    this.router = new Router([{ inc: 1, version: 0, chars: chunk.text.chars }]);
    this.store.chunks.set(1, chunk);
  }

  fold(records: readonly (readonly [readonly number[], readonly Op[], Rank?])[]): void {
    const fold = new Fold(
      this.content,
      this.router.clone(),
      this.maps,
      this.store,
      this.index.clone(),
      new Directory(),
      this.kind,
    );
    for (const [names, ops, rank] of records) {
      fold.ranked(rank);
      const refused = fold.record(ops, names);
      if (refused !== undefined) throw refused;
      this.whole.push(fold.whole);
      this.floored.push(fold.floored);
    }
    const folded = fold.finish(this.bound, this.next, this.version);
    this.kept += folded.kept;
    this.met += folded.met;
    for (const chunk of folded.chunks) this.store.chunks.set(chunk.inc, chunk);
    for (const map of folded.maps) {
      this.store.chunks.delete(map.inc);
      this.maps.insert(map);
    }
    for (const ids of folded.ids) this.store.shelves.set(ids.number, ids);
    this.index = folded.index;
    this.router = folded.router;
    this.version += 1;
  }

  chunks(): Chunk[] {
    const out: Chunk[] = [];
    for (const entry of this.router.entries) {
      const chunk = this.store.chunks.get(entry.inc);
      if (chunk !== undefined) out.push(chunk);
    }
    return out;
  }

  view(): string[] {
    const chunks = this.chunks();
    if (this.content === "text") return [chunks.map((chunk) => chunk.text.render()).join("")];
    if (this.content === "list") return renderList(chunks).map((each) => label(each.id));
    const shelves = this.index.shelves.flatMap((shelf) => {
      const ids = this.store.shelves.get(shelf.number);
      return ids === undefined ? [] : [ids];
    });
    return renderTree(chunks, shelves).map(
      (node) => `${label(node.item.id)}>${node.parent === undefined ? "" : label(node.parent)}`,
    );
  }

  hash(): number {
    const out = new Bytes();
    this.router.write(out);
    this.index.write(out);
    let hash = fnv(0x811c9dc5, out.finish());
    for (const chunk of this.chunks()) hash = fnv(hash, chunk.encode());
    for (const shelf of this.index.shelves) {
      const ids = this.store.shelves.get(shelf.number);
      if (ids !== undefined) hash = fnv(hash, ids.encode());
    }
    return hash;
  }

  line(name: string, expected: readonly string[], kept: number, met: number): boolean {
    const view = this.view();
    const right =
      view.length === expected.length &&
      view.every((each, at) => each === expected[at]) &&
      this.kept === kept &&
      this.met === met;
    process.stdout.write(
      `${JSON.stringify({
        ahead: name,
        view,
        kept: this.kept,
        met: this.met,
        whole: this.whole,
        floored: this.floored,
        digest: hex(this.hash()),
        expected: right,
      })}\n`,
    );
    return right;
  }
}

const text = (): boolean => {
  const field = new Field("text", 4);
  const first = under(1, 7, [1, MEMBER]);
  const second = under(3, 7, [1, MEMBER]);
  field.fold([
    [
      [OWN, MEMBER],
      [
        ahead({ kind: "delete", spans: [span(first, 1, 1)] }),
        { kind: "insert", spans: [span(below(first, 1, 5, [0, OWN]), 0, 1)], text: "k" },
        { kind: "insert", spans: [span(below(second, 1, 5, [0, OWN]), 0, 1)], text: "j" },
      ],
    ],
  ]);
  field.fold([
    [
      [MEMBER],
      [
        { kind: "insert", spans: [span(under(1, 7, [0, MEMBER]), 0, 3)], text: "xyz" },
        { kind: "insert", spans: [span(under(3, 7, [0, MEMBER]), 0, 3)], text: "pqr" },
      ],
    ],
  ]);
  field.fold([[[OWN, MEMBER], [ahead({ kind: "delete", spans: [span(first, 0, 1)] })]]]);
  return field.line("text", ["abkzcdpqjre"], 1, 1);
};

const items = (content: "list" | "tree", again: boolean): boolean => {
  const tree = content === "tree";
  const field = new Field(content, 3);
  const moved = span(under(2, 9, [0, OWN]), 0, 1);
  const first: Op[] = [ahead({ kind: "drop", id: member(1, 0), spans: [] })];
  first.push(
    ahead(
      tree
        ? { kind: "hang", id: member(1, 1), parent: seeded(1), spans: [moved] }
        : { kind: "move", id: member(1, 1), spans: [moved] },
    ),
  );
  if (tree)
    first.push(
      ahead({
        kind: "hang",
        id: member(1, 3),
        parent: seeded(99),
        spans: [span(under(3, 9, [0, OWN]), 0, 1)],
      }),
    );
  field.fold([[[OWN, MEMBER], first]]);
  const len = tree ? 4 : 3;
  const spans = [span(under(1, 7, [0, MEMBER]), 0, len)];
  const placed = Array.from({ length: len }, (_, at) => item(member(0, at)));
  const put: Op = tree
    ? { kind: "nest", parent: undefined, spans, items: placed }
    : { kind: "put", spans, items: placed };
  if (again) field.fold([[[MEMBER], [put]]]);
  field.fold([[[MEMBER], [put]]]);
  const replayed = Number(again);
  return tree
    ? field.line("tree", ["S0>", "S1>", "M1>S1", "M2>", "M3>", "S2>", "S3>"], 3, 3 + replayed)
    : field.line("list", ["S0", "S1", "M2", "S2", "M1", "S3"], 2, 2 + replayed);
};

type Step = readonly [op: Op, whole: boolean, floored?: boolean, rank?: Rank];

/** Every way an op of a list or a tree takes effect whole or in part, one a record ({@link Follow}),
 * each beside whether it did and whether its rank was kept. */
const partial = (content: "list" | "tree"): boolean => {
  const tree = content === "tree";
  const field = new Field(content, NONE);
  const key = (position: number): Span[] => [span(under(1, position, [0, MEMBER]), 0, 1)];
  const put = (counter: number, position: number, parent?: ItemId): Op => {
    const items = [{ id: member(0, counter), value: { k: 1 } }];
    const spans = key(position);
    return tree ? { kind: "nest", parent, spans, items } : { kind: "put", spans, items };
  };
  const moved = (counter: number, position: number, parent?: ItemId): Op => {
    const [id, spans] = [member(0, counter), key(position)];
    return tree ? { kind: "hang", id, parent, spans } : { kind: "move", id, spans };
  };
  const set = (counter: number, value: number): Op => ({
    kind: "set",
    id: member(0, counter),
    key: "k",
    value,
    spans: [],
  });
  const within = (path: string, edit: Edit): Op => ({
    kind: "keyed",
    item: member(0, 0),
    path: [path],
    edit,
    spans: [],
  });
  const dropped = (counter: number): Op => ({ kind: "drop", id: member(0, counter), spans: [] });
  const tag: Edit = { kind: "add", value: 7 };
  const [low, high, top, other] = [ranked(1, 1n), ranked(1, 2n), ranked(1, 3n), ranked(2, 1n)];
  // An item, and one put at the key it took.
  const steps: Step[] = [
    [put(0, 7), true],
    [put(1, 7), false],
    // Its value: the same again, one its rank leaves as a floor, one that floor refuses, and one of
    // another principal, which it neither refuses nor is moved by.
    [set(0, 1), false],
    [set(0, 2), true, true, high],
    [set(0, 3), false, true, low],
    [set(0, 4), true, false, other],
    [set(9, 1), false],
    // Its entries.
    [within("n", { kind: "count", difference: 2 }), true, false, high],
    [within("n", { kind: "count", difference: 0 }), false],
    [within("tags", tag), true, true, high],
    [within("tags", tag), false],
    [within("tags", tag), false, true, low],
    [within("tags", { kind: "unset" }), true, true, top],
    [within("tags", { kind: "unset" }), false],
    // Its place: moved, moved under a floor, and moved onto a key taken.
    [moved(0, 9), true, true, high],
    [moved(0, 11), false, true, low],
    [moved(0, 9), false],
    // Put again as it stands, dropped by an op sent as ahead of it, and dropped again.
    [put(0, 13), false],
    [ahead(dropped(0)), true],
    [dropped(0), false],
    // Dropped ahead of its put, and that put.
    [ahead(dropped(5)), false],
    [put(5, 15), false],
  ];
  if (tree)
    steps.push(
      [put(6, 17), true],
      [put(7, 19, member(0, 6)), true],
      // Under a node that is gone, and under one below itself.
      [put(8, 21, member(0, 5)), false],
      [moved(6, 23, member(0, 7)), false],
      [dropped(6), true],
      // A node whose parent is dropped shows on no page.
      [set(7, 9), false],
      [moved(7, 25), false],
      [dropped(7), false],
    );
  field.fold(steps.map(([op, , , rank]) => [[MEMBER], [op], rank] as const));
  const right = steps.every(
    ([, whole, floored = false], at) => field.whole[at] === whole && field.floored[at] === floored,
  );
  const view = ["S0", "S1", "S2", "S3"].map((each) => (tree ? `${each}>` : each));
  return field.line(`${content} in part`, view, 1, 1) && right;
};

export class Aheads {
  /** Prints the lines; false when a view or a count differs from what the rules give. */
  static run(this: void): boolean {
    const results = [
      text(),
      items("list", false),
      items("tree", false),
      items("list", true),
      items("tree", true),
      partial("list"),
      partial("tree"),
    ];
    return results.every(Boolean);
  }
}
