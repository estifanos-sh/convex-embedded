/**
 * The sequenced protocol's wire fixtures in TypeScript (`crates/bench/src/derive/frames.rs` is
 * the Rust half): fixed messages of every form written by the shipped codec, and the digests both
 * languages derive, one line each as `name hex`. The two halves print the same lines.
 */
import type { Value } from "convex/values";

import { Hex } from "../../src/lib/digest";
import { EmbeddedInadmissibleError } from "../../src/lib/error";
import { recordClaim } from "../../src/sequence/claim";
import { Diff } from "../../src/sequence/diff";
import { Id, Writer } from "../../src/sequence/id";
import { Key } from "../../src/sequence/key";
import {
  type Answer,
  decodeAnswer,
  decodeEntry,
  decodeHead,
  decodeResolved,
  type Edit,
  editBytes,
  encodeAnswer,
  encodeEntry,
  encodeHead,
  encodeRecord,
  type Entry,
  type Path,
  type Record,
  recordCommands,
  resolvedBytes,
} from "../../src/sequence/op";
import type { Kind } from "../../src/sequence/schema";
import { Values } from "../../src/sequence/values";
import { Fold } from "../../src/sequence/fold/field";
import { Ops } from "../../src/sequence/fold/row";
import type { Seed } from "../../../../docs/spec/fields/merge.yaml";
import { Field } from "../../src/sequence/v2/field";
import { FOLD } from "../../src/sequence/v2/integrate";
import { Writers } from "../../src/sequence/v2/codec";
import { Mint } from "../../src/sequence/v2/mint";
import { Edit as Resolved, MarkEdit, MarkOp, Op as Canonical } from "../../src/sequence/v2/ops";
import { decodeRoots, encodeRoots } from "../../src/sequence/v2/roots";
import { OrderPage } from "../../src/sequence/v2/order";
import { type Key as Spot, Memory as Pages } from "../../src/sequence/v2/store";
import { Tag } from "../../src/sequence/v2/tag";
import { Text } from "../../src/sequence/v2/text";
import { Hashes, type Item } from "../../src/sequence/v2/view";
import type { EditForm, OpForm } from "../../src/sequence/v2/ops";
import { Writer as Bytes } from "../../src/lib/writer";

const encoder = new TextEncoder();

/**
 * Snapshot pages cross the wire: a rich text's order, view and mark pages as one version writes
 * them, its runs carrying every field the run codec holds, an override with the floor it stands on
 * among them. Each page is a line, its tree's pages top down.
 */
function pages(writer: Writer, line: (name: string, bytes: Uint8Array) => void): void {
  const id = (clock: number) => new Id(writer, clock);
  const text = Text.rich(3);
  const ops: OpForm[] = [
    { kind: "text", op: { kind: "insert", left: undefined, first: id(1), text: "héllo" } },
    { kind: "text", op: { kind: "insert", left: id(2), first: id(10), text: "ab" } },
    { kind: "mark", op: new MarkOp({ first: id(1), last: id(2) }, "b", true) },
    { kind: "text", op: { kind: "delete", interval: { first: id(4), last: id(4) } } },
  ];
  ops.forEach((op, at) => text.apply(op, new Tag(at + 1, 0), undefined));
  text.order.update(0, 1, (run) => {
    const extra = run.held();
    extra.under = { kind: "after", id: id(9) };
    extra.pin = 7;
    extra.owner = Writer.deployment();
    extra.authored = [...extra.authored, [writer, 3]];
  });
  text.order.update(5, 6, (run) => {
    const extra = run.held();
    extra.under = { kind: "start" };
    extra.pin = 3;
    extra.item = id(30);
    extra.next = id(31);
    extra.latest = id(32);
    extra.retracted = new Tag(5, 1);
  });
  const memory = new Pages();
  memory.stamp(1);
  text.reclaim(Writer.replica("reclaimed"), Writer.replica("successor"));
  const roots = text.persist(memory, new Hashes());
  const tops = encodeRoots(roots);
  line("roots", tops);
  line("roots.read", encodeRoots(decodeRoots(tops)));
  const top = (item: Item | undefined): Spot | undefined =>
    item?.node.kind === "page" ? item.node.key : undefined;
  const trees: (readonly [string, Spot | undefined])[] = [
    ["order", roots.order?.key],
    ["view", top(roots.view)],
    ["marks", top(roots.marks)],
    ["starts", top(roots.starts)],
  ];
  for (const [tree, key] of trees) {
    const stack: Spot[] = key === undefined ? [] : [key];
    let at = 0;
    for (;;) {
      const next = stack.pop();
      if (next === undefined) break;
      const page = memory.read(next);
      line(`page.${tree}.${at}`, page.encode());
      at += 1;
      if (page instanceof OrderPage) {
        if (page.body.kind === "branch")
          for (const child of [...page.body.children].reverse()) stack.push(child.key);
      } else
        for (const item of [...page.items].reverse())
          if (item.node.kind === "page") stack.push(item.node.key);
    }
  }
}

type Line = (name: string, bytes: Uint8Array) => void;

/**
 * One write of `value` onto `field` as a device authors it: its base projected, its changes
 * renumbered to the record's mint walk, then resolved; the field's value after it.
 */
function wrote(
  field: Field,
  value: Value,
  writer: Writer,
  clock: { at: number },
  name: string,
  line: Line,
  lines: string[],
): Value | undefined {
  let rendered: Value;
  try {
    const changes = Diff.edits(field, value, writer, clock.at);
    line(`field.${name}.diff`, editBytes(changes));
    const renumbered = Mint.renumber(changes, writer, clock.at);
    line(`field.${name}.renumbered`, editBytes(renumbered));
    const mint = new Mint(writer, clock.at);
    const edits = field.resolve(
      renumbered,
      { writer, base: 0, pin: 0, seq: FOLD + 1, own: true, names: false },
      mint,
    );
    clock.at = mint.clock;
    line(
      `field.${name}.edits`,
      Bytes.encode((out) => {
        const ids = new Writers();
        for (const edit of edits) edit.write(out, ids);
      }),
    );
    line(`field.${name}.root`, field.root(new Hashes()));
    rendered = field.value();
  } catch (error) {
    lines.push(
      error instanceof EmbeddedInadmissibleError && error.refusal === "limitExceeded"
        ? `field.${name} limitExceeded`
        : `field.${name} refused`,
    );
    return undefined;
  }
  line(`field.${name}.value`, Values.encode(rendered));
  return rendered;
}

/**
 * A document of every kind written through the write law onto a v2 field (a move and items it
 * places in one write), written to pages and opened again; and a tree whose merge would render past
 * Convex's nesting bound.
 */
function persisted(writer: Writer, line: Line, lines: string[]): void {
  const block = (body: string, children: Value[]): Value => ({ body, children });
  const kind: Kind = {
    kind: "map",
    fields: [
      ["blocks", { kind: "tree", item: { kind: "map", fields: [["body", { kind: "text" }]] } }],
      ["n", { kind: "count" }],
      ["tags", { kind: "set" }],
    ],
  };
  const field = new Field(kind);
  const clock = { at: 1000 };
  const first: Value = {
    blocks: [block("a", [block("b", [])]), block("c", [])],
    n: 2,
    plain: "x",
    tags: ["t"],
  };
  const rendered = wrote(field, first, writer, clock, "first", line, lines);
  if (rendered === undefined) return;
  const blocks = Values.get(rendered, "blocks");
  if (!Array.isArray(blocks)) {
    lines.push("field refused");
    return;
  }
  const second: Value = {
    blocks: [...blocks].reverse().concat([block("d", [block("e", [])])]),
    n: 5,
    plain: "y",
    tags: ["t", "u"],
  };
  if (wrote(field, second, writer, clock, "second", line, lines) === undefined) return;
  const memory = new Pages();
  memory.stamp(1);
  let tops: Uint8Array;
  try {
    tops = field.persist(memory, new Hashes());
  } catch {
    lines.push("field.persist refused");
    return;
  }
  line("field.tops", tops);
  try {
    const opened = Field.open(kind, memory, tops);
    const value = Values.encode(opened.value());
    const root = opened.root(new Hashes());
    line("field.opened", value);
    line("field.opened.root", root);
  } catch {
    lines.push("field.opened refused");
  }
  const deep = new Field({ kind: "tree", item: { kind: "map", fields: [] } });
  let nested: Value = [];
  for (let level = 0; level < 40; level++) nested = [{ children: nested }];
  wrote(deep, nested, writer, { at: 5000 }, "deep", line, lines);
}

/** A fold's seeds, which the deployment keeps ({@link Seed}), as `frames.rs` writes them. */
const seeds = (
  writer: Writer,
  line: (name: string, bytes: Uint8Array) => void,
  lines: string[],
): void => {
  const other = Writer.replica("other");
  const mark = (from: number, key: string, to: number, value: Value): Value => ({
    from,
    key,
    to,
    value,
  });
  const rich = (text: string, marks: Value[]): Value => ({ marks, text });
  const item = (body: Value): Value => ({ body });
  const list = (body: Kind): Kind => ({
    kind: "list",
    item: { kind: "map", fields: [["body", body]] },
  });
  const typed = (words: string[]): [Writer, Value][] => words.map((word) => [writer, word]);
  const cases: [string, Kind, [Writer, Value][]][] = [
    [
      "seed.text",
      { kind: "text" },
      [
        [writer, "hello"],
        [other, "hel-lo!"],
      ],
    ],
    [
      "seed.rich",
      { kind: "rich" },
      [
        [writer, rich("hello", [mark(1, "b", 3, true)])],
        [other, rich("hel-lo", [mark(1, "b", 3, null)])],
      ],
    ],
    ["seed.nested", list({ kind: "text" }), [[writer, [item("ab"), item("cd")]]]],
    ["seed.backward", { kind: "text" }, typed(["a", "ba", "cba", "dcba"])],
    ["seed.deleted", { kind: "text" }, typed(["a", "ab", "abc", "abcd", "abcde", "abde"])],
    [
      "seed.marks",
      { kind: "rich" },
      [
        [writer, rich("hello", [])],
        [writer, rich("hello", [mark(0, "b", 2, true)])],
        [
          other,
          rich("hello", [mark(0, "b", 2, true), mark(2, "b", 5, "red"), mark(1, "c", 4, true)]),
        ],
      ],
    ],
    [
      "seed.nestedrich",
      list({ kind: "rich" }),
      [[writer, [item(rich("ab", [mark(0, "b", 1, true)])), item(rich("cd", []))]]],
    ],
  ];
  for (const [name, kind, written] of cases) {
    const fold = new Fold(kind, Fold.TOP);
    const clocks = new Map<string, [number, number]>();
    try {
      written.forEach(([by, value], at) => {
        const [counter, clock] = clocks.get(by.hex) ?? [0, 0];
        const ops = fold.write(undefined, [by, counter + 1], [by, clock], value);
        clocks.set(by.hex, [counter + 1, clock + ops.reduce((sum, op) => sum + Ops.minted(op), 0)]);
        fold.settle(by, counter + 1, at + 1);
      });
      line(name, fold.encode());
    } catch {
      lines.push(`${name} refused`);
    }
  }
};

export async function frames(): Promise<string[]> {
  const lines: string[] = [];
  const line = (name: string, bytes: Uint8Array) => lines.push(`${name} ${Hex.encode(bytes)}`);
  const writer = Writer.replica("replica");
  const id = (clock: number) => new Id(writer, clock);
  const item = id(7);
  const values: Value[] = [
    null,
    false,
    true,
    -129n,
    70_000n,
    -1.5,
    0,
    1e21,
    "b\0c",
    "issues|0123456789abcdef0123456789abcdef1c75",
    "é|0123456789abcdef0123456789abcdefec87",
    "issues|0123456789ABCDEF0123456789abcdef1c75",
    "issues|0123456789abcdef0123456789abcdef1c76",
    "a|b|0123456789abcdef0123456789abcdef1c75",
    "|0123456789abcdef0123456789abcdef1c75",
    Uint8Array.of(0, 255).buffer,
    [1n, "x"],
    { "": null, z: 2 },
  ];
  const edits: Edit[] = [
    { path: [], change: { kind: "insert", rank: 3, text: "héllo" } },
    { path: [{ key: "title" }], change: { kind: "delete", rank: 1, len: 2 } },
    {
      path: [{ key: "title" }],
      change: {
        kind: "mark",
        from: 0,
        to: 4,
        key: "b",
        value: true,
        covers: [
          [id(1), 2],
          [id(9), 2],
        ],
      },
    },
    {
      path: [{ key: "blocks" }],
      change: { kind: "place", parent: item, rank: 0, values: [{ type: "p" }] },
    },
    {
      path: [{ key: "blocks" }, { item }],
      change: { kind: "retract", parent: undefined, rank: 2, id: id(8) },
    },
    { path: [], change: { kind: "move", from: undefined, at: 1, to: item, rank: 0, id: id(5) } },
    { path: [], change: { kind: "assign", key: "k", value: 1n } },
    { path: [], change: { kind: "unset", key: "k" } },
    { path: [], change: { kind: "add", value: "m" } },
    { path: [], change: { kind: "remove", value: "m" } },
    { path: [], change: { kind: "count", delta: -3 } },
    { path: [], change: { kind: "cell", value: null } },
    { path: [], change: { kind: "clear" } },
  ];
  // A text's edits in the v2 record form: an insert by its left origin, a framed range.
  const resolved = [
    new Resolved([], {
      kind: "text",
      edit: { kind: "insert", left: id(1), first: id(100), text: "hé" },
    }),
    new Resolved([], {
      kind: "text",
      edit: { kind: "delete", range: { first: id(1), last: id(3), frame: 1 } },
    }),
  ];
  const record: Record = {
    counter: 42,
    clock: 100,
    since: 40,
    fields: [
      {
        field: encoder.encode("notes:body"),
        base: 9,
        cap: { seq: 9, seal: new Uint8Array(16).fill(7) },
        edits: { kind: "positional", view: new Uint8Array(32).fill(5), edits },
        sig: new Uint8Array(64).fill(3),
      },
      {
        field: encoder.encode("notes:alpha"),
        base: 0,
        edits: { kind: "resolved", edits: resolved },
      },
    ],
  };
  line("record", encodeRecord(record));
  lines.push(`commands ${recordCommands(record)}`);
  // A text's entry: v2 ops in id form, and a drop, the collection watermark.
  const typed: Entry = {
    seq: 79,
    writer: Writer.deployment(),
    counter: 79,
    headOf: { writer, counter: 7 },
    refused: { kind: "rejected", data: "no" },
    root: new Uint8Array(32).fill(9),
    resolved: [
      new Canonical([], {
        kind: "text",
        op: { kind: "insert", left: undefined, first: id(1), text: "ab" },
      }),
      new Canonical([], {
        kind: "text",
        op: { kind: "delete", interval: { first: id(2), last: id(2) } },
      }),
      new Canonical([], { kind: "drop", runs: [[id(9), 3]] }),
    ],
  };
  line("entry.text", encodeEntry(decodeEntry(encodeEntry(typed))));
  // A Head's record form as its log row keeps it, and the feed answers it.
  const head = encodeHead({
    base: 4,
    clock: 0,
    edits: [],
    fixes: Uint8Array.of(0),
    resolved,
  });
  line("head.text", head);
  line("head.resolved", resolvedBytes(decodeHead(head).resolved));
  // Every other kind's v2 forms, each in a container of its own, named by its path: a map's key, or
  // a key under a tree node, what a record and an entry carry.
  const path = (at: number): Path =>
    at % 2 === 1 ? [{ key: `c${at}` }] : [{ key: "blocks" }, { item: id(at) }, { key: "content" }];
  const kinds: EditForm[] = [
    { kind: "mark", edit: new MarkEdit({ first: id(1), last: id(2), frame: 0 }, "b", true) },
    { kind: "mark", edit: new MarkEdit({ first: id(3), last: id(3), frame: 1 }, "b", undefined) },
    {
      kind: "list",
      edit: {
        kind: "place",
        parent: item,
        left: id(5),
        values: [{ type: "p" }, 2n],
      },
    },
    { kind: "list", edit: { kind: "retract", range: { first: id(5), last: id(6), frame: 2 } } },
    {
      kind: "list",
      edit: {
        kind: "move",
        item: id(5),
        leaves: id(5),
        parent: undefined,
        left: undefined,
        value: "b1",
      },
    },
    { kind: "keyed", edit: { kind: "assign", key: "k", value: 1n } },
    { kind: "keyed", edit: { kind: "unset", key: "k" } },
    { kind: "keyed", edit: { kind: "add", value: "m" } },
    { kind: "keyed", edit: { kind: "remove", value: "m" } },
    { kind: "keyed", edit: { kind: "count", value: -3 } },
    { kind: "keyed", edit: { kind: "cell", value: null } },
    { kind: "keyed", edit: { kind: "clear" } },
  ];
  const read = decodeResolved(
    resolvedBytes(kinds.map((form, at) => new Resolved(path(at + 1), form))),
  );
  line("edits.kinds", resolvedBytes(read));
  lines.push(`minted.kinds ${read.reduce((sum, edit) => sum + edit.minted, 0)}`);
  const forms: OpForm[] = [
    { kind: "mark", op: new MarkOp({ first: id(1), last: id(2) }, "b", true) },
    {
      kind: "list",
      op: {
        kind: "place",
        parent: item,
        left: id(5),
        items: [
          [id(20), { kind: "value", value: 2n }],
          [id(5), { kind: "item", item: id(4), value: "b1" }],
        ],
      },
    },
    { kind: "list", op: { kind: "retract", interval: { first: id(5), last: id(6) } } },
    { kind: "list", op: { kind: "unplace", target: id(21), retract: true, fixup: false } },
    { kind: "list", op: { kind: "unplace", target: id(22), retract: false, fixup: true } },
    { kind: "keyed", op: { kind: "count", value: 12 } },
    {
      kind: "drop",
      runs: [
        [id(9), 3],
        [id(30), 1],
      ],
    },
  ];
  line(
    "entry.kinds",
    encodeEntry(
      decodeEntry(
        encodeEntry({
          seq: 80,
          writer: Writer.deployment(),
          counter: 80,
          headOf: undefined,
          refused: undefined,
          root: new Uint8Array(32).fill(8),
          resolved: forms.map((form, at) => new Canonical(path(at + 1), form)),
        }),
      ),
    ),
  );
  line("edits.resolved", resolvedBytes(decodeResolved(resolvedBytes(resolved))));
  pages(writer, line);
  const answers: Answer[] = [
    { kind: "merge", counter: 1 },
    { kind: "head", counter: 2 },
    { kind: "none", counter: 3 },
    { kind: "rejected", counter: 4, data: { code: "NOPE" } },
    { kind: "rejected", counter: 5, data: undefined },
    { kind: "acked", counter: 6 },
    { kind: "outOfOrder", counter: 9, readyThrough: 7 },
    { kind: "clock", counter: 10, clock: 2 ** 40 },
  ];
  // Each answer read back and written again: the codec's decoder takes what its encoder writes.
  answers.forEach((answer, at) =>
    line(`answer.${at}`, encodeAnswer(decodeAnswer(encodeAnswer(answer)))),
  );
  const empty = new Uint8Array();
  line(
    "claim",
    recordClaim(
      {
        deployment: encoder.encode("deployment"),
        replica: encoder.encode("replica"),
        mutation: 42,
        fingerprint: encoder.encode("fingerprint"),
        runtime: encoder.encode("node"),
        function: encoder.encode("notes:edit"),
        args: Values.encode(["a"]),
        idPaths: empty,
        time: 1_700_000_000_000,
        seed: encoder.encode("seed"),
        schedules: empty,
        uploads: empty,
        revisions: empty,
        inserts: empty,
      },
      record,
    ),
  );
  line("writer", writer.bytes);
  line("writer.head", Writer.head(writer, 5).bytes);
  lines.push(`id ${item.text}`);
  values.forEach((value, at) => {
    line(`key.${at}`, Key.of(value));
    line(`value.${at}`, Values.encode(value));
  });
  const cases: [string, Kind, Value][] = [
    ["text", { kind: "text" }, "hello"],
    [
      "rich",
      { kind: "rich" },
      { marks: [{ from: 1, key: "b", to: 3, value: true }], text: "hello" },
    ],
    ["list", { kind: "list", item: { kind: "map", fields: [] } }, [{ v: 1n }]],
    ["ids", { kind: "list", item: { kind: "value" } }, ["a", "b", "a"]],
    ["tree", { kind: "tree", item: { kind: "map", fields: [] } }, [{ children: [{}] }]],
    [
      "map",
      { kind: "map", fields: [["tags", { kind: "set" }]] },
      { a: 1n, bb: null, tags: values },
    ],
    ["count", { kind: "count" }, 5],
    ["cell", { kind: "cell" }, { x: null }],
  ];
  for (const [name, kind, written] of cases) {
    wrote(new Field(kind), written, writer, { at: 1000 }, name, line, lines);
  }
  persisted(writer, line, lines);
  seeds(writer, line, lines);
  return lines;
}
