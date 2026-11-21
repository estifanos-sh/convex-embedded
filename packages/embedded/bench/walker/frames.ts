/**
 * The sequenced protocol's wire fixtures in TypeScript (`crates/bench/src/derive/frames.rs` is
 * the Rust half): fixed messages of every form written by the shipped codec, and the digests both
 * languages derive, one line each as `name hex`. The two halves print the same lines.
 */
import type { Value } from "convex/values";

import { Hex } from "../../src/lib/digest";
import { Id, Writer } from "../../src/sequence/id";
import { Key } from "../../src/sequence/key";
import { decodeEdits, type Edit, editBytes } from "../../src/sequence/op";
import type { Kind } from "../../src/sequence/schema";
import { Values } from "../../src/sequence/values";
import { Fold } from "../../src/sequence/fold/field";
import { Ops } from "../../src/sequence/fold/row";
import type { Seed } from "../../../../docs/spec/fields/merge.yaml";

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
  line("edits", editBytes(decodeEdits(editBytes(edits))));
  line("writer", writer.bytes);
  line("writer.head", Writer.head(writer, 5).bytes);
  lines.push(`id ${item.text}`);
  values.forEach((value, at) => {
    line(`key.${at}`, Key.of(value));
    line(`value.${at}`, Values.encode(value));
  });
  seeds(writer, line, lines);
  return lines;
}
