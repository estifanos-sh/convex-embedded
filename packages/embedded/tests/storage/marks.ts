import { expect, test } from "vitest";

import { Arena } from "../../src/component/merge/arena";
import { Tree, type TreeRead } from "../../src/component/merge/tree";
import { View } from "../../src/component/merge/view";
import { Clock } from "../../src/merge/clock";
import { Frame } from "../../src/merge/frame";
import { concat, hex, unhex } from "../../src/merge/identity";
import type { AuthoredOperation } from "../../src/merge/operation";
import { groupId } from "../testkit/typist";

const encoder = new TextEncoder();
const ACTOR = unhex("ab".repeat(16));
const RICH = { kind: "text", marks: true } as const;

/** A scalar of the insertion `operation`, at `offset`. */
const scalar = (operation: Uint8Array, offset: number) =>
  concat(operation, Uint8Array.of(offset >> 8, offset & 0xff));

/** In-memory arena pages, every page a read returns counted. */
class Pages {
  readonly #pages = new Map<string, ArrayBuffer>();
  reads = 0;

  readonly read: TreeRead = async (ranges) => {
    const found = new Map(
      [...this.#pages].filter(([position]) =>
        ranges.some(([first, last]) => position >= first && position <= last),
      ),
    );
    this.reads += found.size;
    return found;
  };

  write(written: ReadonlyMap<string, Uint8Array>, removed: readonly string[] = []) {
    for (const position of removed) this.#pages.delete(position);
    for (const [position, bytes] of written) this.#pages.set(position, bytes.slice().buffer);
  }
}

/** One writer's root text, each group folded into the arena as it is authored. */
class Text {
  readonly #clock = new Clock(0n, new Uint8Array(32));
  readonly #values = new Pages();
  readonly #order = new Pages();
  #root = Tree.empty;
  #counter = 0n;
  /** The last scalar written, which the next insertion follows. */
  #last: Uint8Array | null = null;

  /** The pages the last group's fold read and wrote. */
  folded = 0;
  /** The scalars the last group's fold walked one by one. */
  walked = 0;

  /** Author and fold one group: `build` returns its operations given the group's first id. */
  async group(build: (operation: (ordinal: number) => Uint8Array) => AuthoredOperation[]) {
    const id = groupId(ACTOR, this.#counter);
    const frame = new Frame(
      {
        groupId: id,
        epoch: 0n,
        authorContextRoot: unhex(this.#clock.root),
        witness: this.#clock.witness(hex(ACTOR)),
      },
      build((ordinal) => concat(id, Uint8Array.of(0, ordinal))),
    );
    this.#counter += 1n;
    const placed = this.#clock.advance(frame.group, frame.root, frame.witness);
    if (placed === undefined || "refused" in placed) throw new Error("the group did not place");
    this.#values.reads = 0;
    this.#order.reads = 0;
    const next = await Arena.values(
      this.#root,
      [{ frame, ...placed }],
      { values: this.#values.read, order: this.#order.read },
      Number(this.#counter) - 1,
    );
    if (next === undefined) throw new Error("the index did not keep the group");
    this.folded =
      this.#values.reads + this.#order.reads + next.update.written.size + next.order.size;
    this.walked = next.walked;
    this.#values.write(next.update.written, next.update.removed);
    this.#order.write(next.order);
    this.#root = next.update.root;
  }

  /** Insert `text` after `after`, else after the last scalar written; its scalars. */
  async insert(text: string, after?: Uint8Array): Promise<Uint8Array[]> {
    let inserted: Uint8Array = new Uint8Array(0);
    await this.group((operation) => {
      inserted = operation(0);
      return [
        {
          type: "textInsert",
          address: null,
          after: after ?? this.#last,
          text: encoder.encode(text),
        },
      ];
    });
    const scalars = Array.from(text, (_, offset) => scalar(inserted, offset));
    if (after === undefined) this.#last = scalars.at(-1) ?? this.#last;
    return scalars;
  }

  async retract(scalars: readonly Uint8Array[]) {
    await this.group(() => [{ type: "textRetract", address: null, scalarIds: scalars }]);
  }

  async mark(scalars: readonly Uint8Array[], key: string) {
    await this.group(() => [
      {
        type: "textMarkAssign",
        address: null,
        scalarIds: scalars,
        key: encoder.encode(key),
        value: { kind: "boolean", value: true },
        affinity: 0b11,
      },
    ]);
  }

  /** The text as a hosted rich read takes it from the arena, and the pages that read reads. */
  async read(): Promise<{ value: unknown; reads: number }> {
    const tail = { checkpoint: undefined, frames: [], heights: new Map(), effects: 0, bytes: 0 };
    const view = new View(this.#root, this.#values.read, this.#order.read, tail);
    this.#values.reads = 0;
    this.#order.reads = 0;
    const value = await view.value("text", RICH);
    return { value, reads: this.#values.reads + this.#order.reads };
  }
}

/**
 * A text whose rendered part is fixed — `RENDERED` scalars, two marks over it — and whose history
 * elsewhere is `hidden` scalars written and retracted, `elsewhere` marks over them.
 */
async function text(hidden: number, elsewhere: number) {
  const field = new Text();
  const { shown } = await build(field, hidden, elsewhere);
  await field.insert("z", shown[20]);
  return { ...(await field.read()), folded: field.folded };
}

/** `field` written as `text` describes; the scalars that render. */
async function build(field: Text, hidden: number, elsewhere: number) {
  const shown = await field.insert("x".repeat(64));
  await field.mark(shown.slice(8, 24), "bold");
  await field.mark(shown.slice(16, 48), "italic");
  const gone: Uint8Array[] = [];
  for (let written = 0; written < hidden; written += 200) {
    gone.push(...(await field.insert("y".repeat(Math.min(200, hidden - written)))));
  }
  const step = Math.max(1, Math.floor(gone.length / elsewhere));
  for (let at = 0; at < elsewhere; at += 1) {
    const from = (at * step) % Math.max(1, gone.length - 4);
    await field.mark(gone.slice(from, from + 4), `k${at % 7}`);
  }
  for (let at = 0; at < gone.length; at += 200) await field.retract(gone.slice(at, at + 200));
  return { shown };
}

/**
 * A hosted rich read of a text renders its scalars and the marks over them from the arena: the
 * pages it reads do not grow with marks elsewhere in the text, nor with the retracted history
 * beside what renders. Counted at 1x and 10x of each.
 */
test("a rich read costs what renders and the marks over it, never marks or history elsewhere", async () => {
  const base = await text(1_000, 20);
  const history = await text(10_000, 20);
  const marks = await text(1_000, 200);
  console.info(
    `pages read: base ${base.reads}, 10x hidden ${history.reads}, 10x marks ${marks.reads}`,
  );
  expect(history.value).toEqual(base.value);
  expect(marks.value).toEqual(base.value);
  // A page path grows with the log of the text's units; nothing else may.
  expect(history.reads).toBeLessThanOrEqual(base.reads + 6);
  expect(marks.reads).toBeLessThanOrEqual(base.reads + 6);
}, 600_000);

/**
 * Folding an insertion inside marked text carries the marks over it to the new scalars: the pages
 * that fold reads and writes do not grow with marks elsewhere in the text, nor with the retracted
 * history beside it. Counted at 1x and 10x of each.
 */
test("an insertion's fold costs the marks at its place, never marks or history elsewhere", async () => {
  const base = await text(1_000, 20);
  const history = await text(10_000, 20);
  const marks = await text(1_000, 200);
  expect(
    [history.folded, marks.folded],
    `pages folded: base ${base.folded}, 10x hidden ${history.folded}, 10x marks ${marks.folded}`,
  ).toSatisfy(([wide, many]: number[]) => wide <= base.folded + 6 && many <= base.folded + 6);
}, 600_000);

/**
 * `elsewhere` marks over the scalar after a stretch of `hidden` retracted ones, typed one at a
 * time, each mark expanding across the stretch to the scalar its author held before it; the
 * scalars the last one's fold walked.
 */
async function beside(hidden: number, elsewhere: number): Promise<number> {
  const field = new Text();
  const shown = await field.insert("x".repeat(64));
  const gone: Uint8Array[] = [];
  let after: Uint8Array | undefined = shown[31];
  for (let typed = 0; typed < hidden; typed += 1) {
    const [scalar] = await field.insert("y", after);
    if (scalar !== undefined) gone.push(scalar);
    after = scalar;
  }
  for (let at = 0; at < gone.length; at += 200) await field.retract(gone.slice(at, at + 200));
  for (let at = 0; at < elsewhere; at += 1) await field.mark(shown.slice(32, 33), `k${at % 7}`);
  return field.walked;
}

/**
 * Freezing a mark's window reads its ends by rank when its author held what renders: the scalars
 * a mark's fold walks do not grow with a retracted stretch its window expands across, nor with
 * the marks beside it. Counted at 1x and 10x of both at once.
 */
test("freezing a mark costs its named run, never the stretch it expands across", async () => {
  const base = await beside(300, 20);
  const wide = await beside(3_000, 200);
  expect(wide, `scalars walked: base ${base}, 10x stretch and marks ${wide}`).toBeLessThanOrEqual(
    base,
  );
}, 1_200_000);
