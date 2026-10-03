import { expect, test } from "vitest";

import { Arena } from "../../src/component/merge/arena";
import { FieldEngine } from "../../src/component/merge/engine";
import { Tree, type TreeRead } from "../../src/component/merge/tree";
import { View } from "../../src/component/merge/view";
import { Clock } from "../../src/merge/clock";
import { Frame } from "../../src/merge/frame";
import { hex, unhex } from "../../src/merge/identity";
import type { AuthoredOperation } from "../../src/merge/operation";
import { groupId } from "../testkit/typist";

const encoder = new TextEncoder();
const WRITERS = [unhex("ab".repeat(16)), unhex("cd".repeat(16)), unhex("ef".repeat(16))];

/**
 * A map field written by three writers, each group folded into in-memory arena pages as it is
 * placed, and the same groups replayed by the engine.
 */
class Field {
  readonly #clock = new Clock(0n, new Uint8Array(32));
  readonly #pages = new Map<string, ArrayBuffer>();
  readonly #order = new Map<string, ArrayBuffer>();
  readonly #engine = new FieldEngine(0n);
  readonly #counters = WRITERS.map(() => 0n);
  #root = Tree.empty;
  #folded = 0;

  static #read(pages: ReadonlyMap<string, ArrayBuffer>): TreeRead {
    return async (ranges) =>
      new Map(
        [...pages].filter(([position]) =>
          ranges.some(([first, last]) => position >= first && position <= last),
        ),
      );
  }

  /** The values entries the arena keeps, by key. */
  async entries(): Promise<string[]> {
    return (await Tree.entries(this.#root, Field.#read(this.#pages))).map(([key]) => key);
  }

  /** `writer` assigns `value` to `key`, having seen every group placed before. */
  async assign(writer: number, key: string, value: string) {
    const actor = WRITERS[writer] ?? new Uint8Array(16);
    const counter = this.#counters[writer] ?? 0n;
    this.#counters[writer] = counter + 1n;
    const operations: AuthoredOperation[] = [
      {
        type: "mapAssign",
        address: null,
        key: encoder.encode(key),
        value: { kind: "string", value },
      },
    ];
    const frame = new Frame(
      {
        groupId: groupId(actor, counter),
        epoch: 0n,
        authorContextRoot: unhex(this.#clock.root),
        witness: this.#clock.witness(hex(actor)),
      },
      operations,
    );
    const placed = this.#clock.advance(frame.group, frame.root, frame.witness);
    if (placed === undefined || "refused" in placed) throw new Error("the group did not place");
    const next = await Arena.values(
      this.#root,
      [{ frame, ...placed }],
      { values: Field.#read(this.#pages), order: Field.#read(this.#order) },
      this.#folded,
    );
    if (next === undefined) throw new Error("the index did not keep the group");
    this.#folded += 1;
    for (const position of next.update.removed) this.#pages.delete(position);
    for (const [position, bytes] of next.update.written)
      this.#pages.set(position, bytes.slice().buffer);
    for (const [position, bytes] of next.order) this.#order.set(position, bytes.slice().buffer);
    this.#root = next.update.root;
    this.#engine.import(frame.bytes.slice().buffer, "doc");
  }

  async viewed(): Promise<unknown> {
    const tail = { checkpoint: undefined, frames: [], heights: new Map(), effects: 0, bytes: 0 };
    return await new View(
      this.#root,
      Field.#read(this.#pages),
      Field.#read(this.#order),
      tail,
    ).value("map");
  }

  materialized(): unknown {
    return this.#engine.materialize("doc");
  }
}

/**
 * An operation too long to sit in its slot's entry is kept in pieces beside it: the arena keeps
 * every such history and reads it as the engine does, and a contribution its slot drops takes its
 * pieces with it, so the pieces kept are the live contributions'.
 */
test("long operations are kept in pieces and leave with the contributions that carry them", async () => {
  const field = new Field();
  const long = (fill: string) => fill.repeat(150_000);
  await field.assign(0, "body", long("a"));
  await field.assign(1, "body", long("b"));
  await field.assign(2, "title", long("t"));
  expect(await field.viewed()).toEqual(field.materialized());
  const kept = async () => (await field.entries()).filter((key) => key.startsWith('["bytes"'));
  const before = await kept();
  expect(before.length).toBeGreaterThan(0);
  // Writer 0 has now seen both of `body`'s contributions, and replaces them.
  await field.assign(0, "body", "short");
  expect(await field.viewed()).toEqual(field.materialized());
  const after = await kept();
  expect(after.every((key) => key.includes(hex(WRITERS[2] ?? new Uint8Array(0))))).toBe(true);
}, 600_000);
