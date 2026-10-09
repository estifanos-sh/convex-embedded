import { Console } from "node:console";
import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { afterAll, expect, test, vi } from "vitest";

import { api } from "../../src/component/_generated/api";
import { LEAF_BYTES } from "../../src/component/merge/tree";

/** The text an order page keeps: twice its mean of 32 runs, each of at most 256 scalars. */
const ORDER_PAGE_TEXT = 2 * 32 * 256;
import { bytesHash } from "../../src/lib/hash";
import { sha256Digest } from "../../src/lib/sha";
import { Clock } from "../../src/merge/clock";
import { Frame, UNSCOPED_LINEAGE } from "../../src/merge/frame";
import { unhex } from "../../src/merge/identity";
import type { AuthoredOperation } from "../../src/merge/operation";
import { Host, type Address, type Cost, type MergeEffect } from "../testkit/hosted";
import { KINDS, Writer, encoder } from "../testkit/fold";
import { settings } from "../testkit/merge/history";
import { Scaling, type Shape } from "../testkit/scaling";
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
  readonly #clock = new Clock(UNSCOPED_LINEAGE);
  #effects = 0;

  constructor(
    readonly at: Address,
    readonly kind: "count" | "set",
  ) {}

  async add() {
    const value = `m${this.#counter}`;
    const operation: AuthoredOperation =
      this.kind === "count"
        ? { type: "countAdd", address: null, delta: 1n }
        : { type: "setAdd", address: null, value: { kind: "string", value } };
    const frame = new Frame(
      {
        groupId: groupId(this.#actor, this.#counter),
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
      payload,
      hash,
      intent: { op: "merge", updateHash: hash },
    };
    const commit = () => {
      this.#clock.advance(frame.group, frame.root, frame.witness);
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

    const step = await typist.splice(typist.length, 0, "x");
    const pushed = await host.push([step.effect]);
    expect(pushed.result.outcome).toBe("applied");
    step.commit();
    record("push.merge", height, pushed);

    const materialized = await host.measure((ctx) =>
      ctx.runQuery(api.protocol.materialize, {
        rows: [{ table: at.table, rowId: at.rowId, fields: [at.field] }],
      }),
    );
    record("materialize", height, materialized);

    const causal = await host.measure((ctx) =>
      ctx.runQuery(api.protocol.causalRead, { ...at, cursor: null }),
    );
    record("pull.causal.first", height, causal);
  }
});

/**
 * A witnessed push reads what the log names and never its payloads; applying its group reads the
 * order page holding its anchor, which keeps a page of the pasted text's runs whatever the paste's
 * length: the slack is one such page.
 */
test("a merge witness reads what the log names, never its payloads, as it scales", async () => {
  // The log stays whole: no scheduled image or collection runs here.
  vi.useFakeTimers();
  const at: Address = { table: "documents", rowId: "documents:witness", field: "body" };
  const scaling = new Scaling([Scaling.flat("length", 240, 3_200)], {
    slack: { bytesRead: ORDER_PAGE_TEXT },
  });
  await scaling.run(2, async (shape: Shape) => {
    const length = shape["length"] ?? 0;
    const host = new Host();
    const typist = new Typist(at);
    await grow(host, typist, 1);
    const cursor = await host.first(at);
    for (let pushed = 0; pushed < 32; pushed += 1) {
      const step = await typist.splice(typist.length, 0, "b".repeat(length));
      expect((await host.push([step.effect])).result.outcome).toBe("applied");
      step.commit();
    }
    const step = await typist.splice(typist.length, 0, "x");
    const witnessed = await host.push([step.effect], [{ ...at, cursor, genesis: false }]);
    expect(witnessed.result.outcome).toBe("applied");
    return { bytesRead: witnessed.cost.bytesRead };
  });
  vi.useRealTimers();
});

test("a keystroke anchored in a paste reads what the paste names, never its text, as it scales", async () => {
  const at: Address = { table: "documents", rowId: "documents:paste", field: "body" };
  const scaling = new Scaling([Scaling.flat("paste", 2_000, 4_000)], {
    factor: 8,
    slack: { bytesRead: 8_000 },
  });
  await scaling.run(2, async (shape: Shape) => {
    const length = shape["paste"] ?? 0;
    const host = new Host();
    const typist = new Typist(at);
    await grow(host, typist, 1);
    const paste = await typist.splice(typist.length, 0, "p".repeat(length));
    expect((await host.push([paste.effect])).result.outcome).toBe("applied");
    paste.commit();
    const step = await typist.splice(typist.length, 0, "x");
    const typed = await host.push([step.effect]);
    expect(typed.result.outcome).toBe("applied");
    return { bytesRead: typed.cost.bytesRead };
  });
});

// Read cost laws: the hosted value read costs the visible text, never the history behind it. A text
// reads the rendered text its checkpoint's order keeps, and the unfolded tail.
test("materializing a text costs its visible text, not the history behind it, as it scales", async () => {
  const at: Address = { table: "documents", rowId: "documents:history", field: "body" };
  // The unfolded tail a size leaves, up to a fold's cadence of groups, rides on top of the read
  // whatever the history: measured 10 to 22 KB between 256 and 5,120 groups.
  const scaling = new Scaling([Scaling.flat("history", 256, 512)], {
    slack: { bytesRead: 16_384, documentsRead: 4 },
  });
  await scaling.run(2, async (shape: Shape) => {
    const history = shape["history"] ?? 0;
    const host = new Host();
    const typist = new Typist(at);
    await grow(host, typist, history);
    for (let left = typist.length; left > 64; left = typist.length) {
      const step = await typist.splice(0, Math.min(left - 64, 1_024), "");
      expect((await host.push([step.effect])).result.outcome).toBe("applied");
      step.commit();
    }
    await host.scheduled();
    const read = await host.measure((ctx) =>
      ctx.runQuery(api.protocol.materialize, {
        rows: [{ table: at.table, rowId: at.rowId, fields: [at.field] }],
      }),
    );
    expect(read.result).toEqual([
      { table: at.table, rowId: at.rowId, values: { body: "a".repeat(64) } },
    ]);
    record("materialize.history", history, read);
    return { bytesRead: read.cost.bytesRead, documentsRead: read.cost.documentsRead };
  });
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
  return survivors.map((_, index) => `v${history - 1 - index}`);
}

/**
 * An actor whose first operation's placement starts an order page: its identity hashes to a level
 * past the leaves, so a move it authors splits the leaf it lands in.
 */
function splitter(seed: number): string {
  for (let index = seed; ; index += 1) {
    const actor = index.toString(16).padStart(32, "a");
    if ((sha256Digest(encoder.encode(`order\0${actor}00000000000000000000`))[0] ?? 255) < 8)
      return actor;
  }
}

/**
 * A push writes pages bounded by its operations and a log factor, whatever leaf it splits: a move
 * whose placement starts a page splits the leaf it lands in, and the items the split moves keep
 * their spots under the homes they share, never a values leaf each. Drawn moves of a drawn element
 * to a drawn place in a list of `items`, each by an actor whose move starts a page.
 */
test("a move that splits an order leaf writes pages bounded by the move, as the list scales", async () => {
  const at: Address = { table: "projects", rowId: "projects:split", field: "board" };
  // The leaves it writes fill as the list grows: a leaf's bytes more at most.
  const scaling = new Scaling([Scaling.flat("items", 240, 480)], {
    slack: { bytesWritten: LEAF_BYTES },
  });
  await hegel.testAsync(async (tc) => {
    const moved = tc.draw(gs.floats({ minValue: 0, maxValue: 1 }));
    const anchored = tc.draw(gs.floats({ minValue: 0, maxValue: 1 }));
    const mover = splitter(tc.draw(gs.integers({ minValue: 0, maxValue: 1 << 20 })));
    await scaling.check(tc, async (shape) => {
      const items = shape["items"] ?? 0;
      const host = new Host();
      const writer = new Writer(at, "doc");
      const move = new Writer(at, "doc", mover);
      let container: Uint8Array = new Uint8Array(0);
      const created = await writer.push(host, (id) => {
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
      move.see(created.frame);
      const elements: Uint8Array[] = [];
      for (let start = 0; start < items; start += 240) {
        const pushed = await writer.push(host, (id) =>
          Array.from({ length: Math.min(240, items - start) }, (_, index): AuthoredOperation => {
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
        move.see(pushed.frame);
      }
      const element = elements[Math.floor(moved * (elements.length - 1))] ?? null;
      const after = elements[Math.floor(anchored * (elements.length - 1))] ?? null;
      if (element === null) throw new Error("no element");
      const { cost } = await move.push(host, () => [
        {
          type: "sequenceMove",
          address: container,
          elementId: element,
          after: after === element ? null : after,
        },
      ]);
      return { documentsWritten: cost.documentsWritten, bytesWritten: cost.bytesWritten };
    });
  }, settings(4));
});

// Read cost laws: a doc's hosted value read costs what renders, never the history behind it. A
// sequence reads the rendered placements its checkpoint's order keeps, which carry their values.
test("materializing a sequence costs its elements, never the history behind them, as it scales", async () => {
  // A slice of 240-operation groups reschedules its fold; only the explicit folds below run.
  vi.useFakeTimers();
  const scaling = new Scaling(
    [Scaling.flat("hidden", 480, 960), Scaling.linear("visible", 48, 96)],
    {
      slack: { bytesRead: 4_096, documentsRead: 4 },
    },
  );
  // The fake timers end with the test, pass or fail, so no later test runs without its folds.
  try {
    await scaling.run(3, async (shape: Shape) => {
      const visible = shape["visible"] ?? 0;
      const history = (shape["hidden"] ?? 0) + visible;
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
      return { bytesRead: read.cost.bytesRead, documentsRead: read.cost.documentsRead };
    });
  } finally {
    vi.useRealTimers();
  }
});

afterAll(() => {
  if (report.length > 0) new Console(process.stdout).table(report);
});

test.each(["count", "set"] as const)(
  "a %s push reads what it names, not the field's history, as it scales",
  async (kind) => {
    const at: Address = { table: "documents", rowId: `documents:${kind}`, field: kind };
    // Applying the group walks the values tree, a level deeper past the log factor: one leaf more.
    await new Scaling([Scaling.flat("height", 256, 384)], {
      slack: { bytesRead: 4_096 + LEAF_BYTES },
    }).run(2, async (shape: Shape) => {
      const host = new Host();
      const adder = new Adder(at, kind);
      for (let remaining = shape["height"] ?? 0; remaining > 0; remaining -= 16) {
        const effects: MergeEffect[] = [];
        for (let index = 0; index < Math.min(16, remaining); index += 1) {
          const step = await adder.add();
          effects.push(step.effect);
          step.commit();
        }
        expect((await host.push(effects)).result.outcome).toBe("applied");
        await host.scheduled();
      }
      const step = await adder.add();
      const pushed = await host.push([step.effect]);
      expect(pushed.result.outcome).toBe("applied");
      return { bytesRead: pushed.cost.bytesRead };
    });
  },
);

/**
 * A push applies its group to the arena: it reads a path down each tree, and writes the page
 * versions it adds and patches the ones they close, a path's worth however much history lies
 * behind it. Its path over more history may cross one more leaf, at most a leaf's bytes.
 */
test("a device's text splice push reads and writes what it names, flat within a log factor of its history and text, as it scales", async () => {
  const at: Address = { table: "documents", rowId: "documents:splice", field: "body" };
  // Each tree the push walks (values, order, root, the clock, the directory) may be one level
  // deeper: a document more each to read, a version more each to write and close, and a leaf's
  // bytes more on each of the order and values paths it reads and writes.
  const scaling = new Scaling([Scaling.flat("history", 480, 960)], {
    slack: {
      documentsRead: 5,
      documentsWritten: 10,
      bytesRead: 2 * LEAF_BYTES,
      bytesWritten: 2 * LEAF_BYTES,
    },
  });
  await scaling.run(2, async (shape: Shape) => {
    const history = shape["history"] ?? 0;
    const host = new Host();
    const typist = new Typist(at);
    await grow(host, typist, history + 24);
    const step = await typist.splice(Math.floor(typist.length / 2), 2, "yz");
    const pushed = await host.push([step.effect]);
    expect(pushed.result.outcome).toBe("applied");
    step.commit();
    record("push.splice.history", history, pushed);
    return pushed.cost;
  });
});
