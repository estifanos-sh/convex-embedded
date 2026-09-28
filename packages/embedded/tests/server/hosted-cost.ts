import { Console } from "node:console";
import { afterAll, expect, test, vi } from "vitest";

import { api, internal } from "../../src/component/_generated/api";
import { bytesHash } from "../../src/lib/hash";
import { Clock } from "../../src/merge/clock";
import { Frame } from "../../src/merge/frame";
import { unhex } from "../../src/merge/identity";
import type { AuthoredOperation } from "../../src/merge/operation";
import { Host, type Address, type Cost, type MergeEffect } from "../testkit/hosted";
import { KINDS, Writer, encoder } from "../testkit/fold";
import { Typist, grow, groupId } from "../testkit/typist";

const configured = (process.env.EMBEDDED_HOSTED_COST_HEIGHTS ?? "")
  .split(",")
  .filter((entry: string) => entry.length > 0)
  .map(Number);
/** Heights the cost table is taken at; the lane measures one, a profiling run names its own. */
const heights = configured.length > 0 ? configured : [128];
const report: Array<{ name: string; height: number; ms: number } & Cost> = [];
vi.setConfig({ testTimeout: 1_800_000 });

/** One device adding to a count or a set field, authoring each add as the group a client would. */
class Adder {
  readonly actorId = "11223344556677889900aabbccddeeff";
  readonly #actor = unhex(this.actorId);
  #counter = 0n;
  readonly #clock = new Clock(0n);
  #effects = 0;

  constructor(
    readonly at: Address,
    readonly kind: "count" | "set",
  ) {}

  async add(as: "intent" | "merge") {
    const value = `m${this.#counter}`;
    const operation: AuthoredOperation =
      this.kind === "count"
        ? { type: "countAdd", address: null, delta: 1n }
        : { type: "setAdd", address: null, value: { kind: "string", value } };
    const frame = new Frame(
      {
        groupId: groupId(this.#actor, this.#counter),
        epoch: 0n,
        authorContextRoot: unhex(this.#clock.root),
        authorContext: this.#clock.context.leaves,
      },
      [operation],
    );
    const payload = frame.bytes.slice().buffer;
    this.#effects += 1;
    const hash = await bytesHash(payload);
    const effect: MergeEffect = {
      effectId: `${this.at.rowId}/${this.at.field}:${this.#effects}`,
      actorId: this.actorId,
      ...this.at,
      kind: this.kind,
      paged: false,
      payload,
      hash,
      intent:
        as === "merge"
          ? { op: "merge", updateHash: hash }
          : this.kind === "count"
            ? { op: "add", delta: 1 }
            : { op: "add", value },
    };
    const commit = () => {
      this.#clock.advance(frame.group, frame.root, frame.context);
      this.#counter += 1n;
    };
    return { effect, commit };
  }
}

function record(name: string, height: number, sample: { cost: Cost; ms: number }) {
  report.push({ name, height, ...sample.cost, ms: Math.round(sample.ms) });
}

test("hosted cost by retained history", async () => {
  const at: Address = { table: "documents", rowId: "documents:cost", field: "body" };
  for (const height of heights) {
    const host = new Host();
    const typist = new Typist(at);
    await grow(host, typist, height);
    const id = await host.fieldId(at);

    const skipped = await host.measure((ctx) =>
      ctx.runQuery(internal.protocol.foldRead, { fieldId: id, epoch: 0 }),
    );
    record("fold.read.skipped", height, skipped);

    for (const as of ["splice", "merge"] as const) {
      const step = await typist.splice(typist.length, 0, "x", as);
      const pushed = await host.push([step.effect]);
      expect(pushed.result.outcome).toBe("applied");
      step.commit();
      record(`push.${as}`, height, pushed);
    }

    const materialized = await host.measure((ctx) =>
      ctx.runQuery(api.protocol.materialize, {
        rows: [{ table: at.table, rowId: at.rowId, fields: [at.field] }],
      }),
    );
    record("materialize", height, materialized);

    const causal = await host.measure((ctx) =>
      ctx.runQuery(api.protocol.causalRead, { ...at, epoch: 0, cursor: null }),
    );
    record("pull.causal.first", height, causal);

    let due = await host.measure((ctx) =>
      ctx.runQuery(internal.protocol.foldRead, { fieldId: id, epoch: 0 }),
    );
    for (let extra = 0; due.result === null && extra < 4096; extra += 16) {
      await grow(host, typist, 16);
      due = await host.measure((ctx) =>
        ctx.runQuery(internal.protocol.foldRead, { fieldId: id, epoch: 0 }),
      );
    }
    record("fold.read.due", height, due);
  }
});

test("a fold that is not due reads the checkpoint row, never its bytes", async () => {
  const at: Address = { table: "documents", rowId: "documents:skip", field: "body" };
  const skipped: Cost[] = [];
  for (const height of [64, 1024]) {
    const host = new Host();
    const typist = new Typist(at);
    await grow(host, typist, height);
    const id = await host.fieldId(at);
    const read = await host.measure((ctx) =>
      ctx.runQuery(internal.protocol.foldRead, { fieldId: id, epoch: 0 }),
    );
    expect(read.result).toBeNull();
    skipped.push(read.cost);
  }
  const [small, large] = skipped;
  if (small === undefined || large === undefined) throw new Error("samples missing");
  expect(large.documentsRead).toBeLessThanOrEqual(small.documentsRead);
  expect(large.bytesRead).toBeLessThan(small.bytesRead * 2);
});

test("a merge witness reads what the log names, never its payloads", async () => {
  const at: Address = { table: "documents", rowId: "documents:witness", field: "body" };
  const reads: number[] = [];
  for (const length of [240, 32_000]) {
    const host = new Host();
    const typist = new Typist(at);
    await grow(host, typist, 1);
    const cursor = await host.first(at);
    for (let pushed = 0; pushed < 32; pushed += 1) {
      const step = await typist.splice(typist.length, 0, "b".repeat(length), "merge");
      expect((await host.push([step.effect])).result.outcome).toBe("applied");
      step.commit();
    }
    const step = await typist.splice(typist.length, 0, "x", "merge");
    const witnessed = await host.push([step.effect], [{ ...at, epoch: 0, cursor, genesis: false }]);
    expect(witnessed.result.outcome).toBe("applied");
    reads.push(witnessed.cost.bytesRead);
  }
  const [small, large] = reads;
  if (small === undefined || large === undefined) throw new Error("samples missing");
  expect(large).toBeLessThan(small * 2);
});

test("a keystroke anchored in a paste reads what the paste names, never its text", async () => {
  const at: Address = { table: "documents", rowId: "documents:paste", field: "body" };
  const reads: number[] = [];
  for (const length of [4_000, 32_000]) {
    const host = new Host();
    const typist = new Typist(at);
    await grow(host, typist, 1);
    const paste = await typist.splice(typist.length, 0, "p".repeat(length), "merge");
    expect((await host.push([paste.effect])).result.outcome).toBe("applied");
    paste.commit();
    const step = await typist.splice(typist.length, 0, "x", "merge");
    const typed = await host.push([step.effect]);
    expect(typed.result.outcome).toBe("applied");
    reads.push(typed.cost.bytesRead);
  }
  const [small, large] = reads;
  if (small === undefined || large === undefined) throw new Error("samples missing");
  expect(large).toBeLessThan(small * 2);
  expect(large).toBeLessThan(small + 8_000);
});

// Read cost laws: the hosted value read costs the visible text, never the history behind it. A text
// reads the rendered text its checkpoint's order keeps, and the unfolded tail.
test("materializing a text costs its visible text, not ten times the history behind it", async () => {
  const at: Address = { table: "documents", rowId: "documents:history", field: "body" };
  const costs: Cost[] = [];
  for (const history of [256, 2_560]) {
    const host = new Host();
    const typist = new Typist(at);
    await grow(host, typist, history);
    for (let left = typist.length; left > 64; left = typist.length) {
      const step = await typist.splice(0, Math.min(left - 64, 1_024), "", "merge");
      expect((await host.push([step.effect])).result.outcome).toBe("applied");
      step.commit();
    }
    await host.folds();
    const read = await host.measure((ctx) =>
      ctx.runQuery(api.protocol.materialize, {
        rows: [{ table: at.table, rowId: at.rowId, fields: [at.field] }],
      }),
    );
    expect(read.result).toEqual([
      { table: at.table, rowId: at.rowId, values: { body: "a".repeat(64) } },
    ]);
    record("materialize.history", history, read);
    costs.push(read.cost);
  }
  const [small, large] = costs;
  if (small === undefined || large === undefined) throw new Error("samples missing");
  expect(large.bytesRead).toBeLessThanOrEqual(small.bytesRead + small.bytesRead / 4 + 4_096);
  expect(large.documentsRead).toBeLessThanOrEqual(small.documentsRead + 4);
});

/**
 * A doc whose root publishes one sequence under `items`, holding `visible` elements after
 * `history` inserts, the rest retracted and every survivor moved once, folded.
 */
async function sequence(host: Host, at: Address, history: number, visible: number) {
  const writer = new Writer(at, "doc");
  let container: Uint8Array = new Uint8Array(0);
  await writer.push(host, (id) => {
    container = id(0);
    return [
      { type: "containerCreate", kind: KINDS.indexOf("sequence") },
      {
        type: "mapAssign",
        address: null,
        key: encoder.encode("items"),
        value: { kind: "container", operationId: container },
      },
    ];
  });
  const elements: Uint8Array[] = [];
  for (let start = 0; start < history; start += 240) {
    await writer.push(host, (id) =>
      Array.from({ length: Math.min(240, history - start) }, (_, index): AuthoredOperation => {
        const after = elements.at(-1) ?? null;
        elements.push(id(index));
        return {
          type: "sequenceInsert",
          address: container,
          after,
          value: { kind: "string", value: `v${start + index}` },
        };
      }),
    );
  }
  const retracted = elements.slice(0, history - visible);
  for (let start = 0; start < retracted.length; start += 240) {
    await writer.push(host, () =>
      retracted.slice(start, start + 240).map((elementId): AuthoredOperation => ({
        type: "sequenceRetract",
        address: container,
        elementId,
      })),
    );
  }
  const survivors = elements.slice(history - visible);
  for (let start = 0; start < survivors.length; start += 240) {
    await writer.push(host, () =>
      survivors.slice(start, start + 240).map((elementId): AuthoredOperation => ({
        type: "sequenceMove",
        address: container,
        elementId,
        after: null,
      })),
    );
  }
  await host.fold(at);
  return survivors.map((_, index) => `v${history - 1 - index}`);
}

// Read cost laws: a doc's hosted value read costs what renders, never the history behind it. A
// sequence reads the rendered placements its checkpoint's order keeps, which carry their values.
test("materializing a sequence costs its elements, flat at 1x and 10x history and ~10x per element", async () => {
  const costs: Cost[] = [];
  for (const [history, visible] of [
    [480, 48],
    [4_800, 48],
    [4_800, 480],
  ] as const) {
    const at: Address = {
      table: "projects",
      rowId: `projects:${history}:${visible}`,
      field: "board",
    };
    const host = new Host();
    const expected = await sequence(host, at, history, visible);
    const read = await host.measure((ctx) =>
      ctx.runQuery(api.protocol.materialize, {
        rows: [{ table: at.table, rowId: at.rowId, fields: [at.field] }],
      }),
    );
    expect(read.result).toEqual([
      { table: at.table, rowId: at.rowId, values: { board: { items: expected } } },
    ]);
    record(`materialize.sequence.${visible}`, history, read);
    costs.push(read.cost);
  }
  const [small, large, wide] = costs;
  if (small === undefined || large === undefined || wide === undefined) {
    throw new Error("samples missing");
  }
  expect(large.bytesRead).toBeLessThanOrEqual(small.bytesRead + small.bytesRead / 4 + 4_096);
  expect(large.documentsRead).toBeLessThanOrEqual(small.documentsRead + 4);
  expect(wide.bytesRead).toBeLessThanOrEqual(12 * large.bytesRead);
  expect(wide.documentsRead).toBeLessThanOrEqual(12 * large.documentsRead);
});

afterAll(() => {
  if (report.length > 0) new Console(process.stdout).table(report);
});

test.each(["count", "set"] as const)(
  "a %s intent push reads what it names, not the field's history",
  async (kind) => {
    const at: Address = { table: "documents", rowId: `documents:${kind}`, field: kind };
    const reads: number[] = [];
    for (const height of [256, 4096]) {
      const host = new Host();
      const adder = new Adder(at, kind);
      for (let remaining = height; remaining > 0; remaining -= 16) {
        const effects: MergeEffect[] = [];
        for (let index = 0; index < Math.min(16, remaining); index += 1) {
          const step = await adder.add("merge");
          effects.push(step.effect);
          step.commit();
        }
        expect((await host.push(effects)).result.outcome).toBe("applied");
        await host.folds();
      }
      const step = await adder.add("intent");
      const pushed = await host.push([step.effect]);
      expect(pushed.result.outcome).toBe("applied");
      reads.push(pushed.cost.bytesRead);
    }
    const [small, large] = reads;
    if (small === undefined || large === undefined) throw new Error("samples missing");
    expect(large).toBeLessThan(small * 2);
  },
);

test("a text splice intent push reads what it names, flat within a log factor at 1x and 10x history and text", async () => {
  const at: Address = { table: "documents", rowId: "documents:splice", field: "body" };
  const costs: Cost[] = [];
  for (const history of [480, 4_800]) {
    const host = new Host();
    const typist = new Typist(at);
    // Past the last fold due, 24 groups stay in the unfolded tail at both sizes.
    await grow(host, typist, history + 24);
    const step = await typist.splice(Math.floor(typist.length / 2), 2, "yz", "splice");
    const pushed = await host.push([step.effect]);
    expect(pushed.result.outcome).toBe("applied");
    step.commit();
    record("push.splice.history", history, pushed);
    costs.push(pushed.cost);
  }
  const [small, large] = costs;
  if (small === undefined || large === undefined) throw new Error("samples missing");
  const factor = Math.log(4_800) / Math.log(480);
  expect(large.documentsRead).toBeLessThanOrEqual(Math.ceil(small.documentsRead * factor));
  expect(large.bytesRead).toBeLessThanOrEqual(Math.ceil(small.bytesRead * factor));
});
