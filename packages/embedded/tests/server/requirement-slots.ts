import { ConvexError } from "convex/values";
import { describe, expect, test } from "vitest";

import { api } from "../../src/component/_generated/api";
import { FieldEngine } from "../../src/component/merge/engine";
import { bytesHash } from "../../src/lib/hash";
import type { ContextLeaf } from "../../src/merge/clock";
import { operationText, type Frame } from "../../src/merge/frame";
import { hex } from "../../src/merge/identity";
import { CONTAINER_KINDS, type AuthoredOperation } from "../../src/merge/operation";
import type { Requirement } from "../../src/merge/requirement";
import { Host, type Address, type MergeEffect } from "../testkit/hosted";
import { ACTOR, OTHER, THIRD, frame, operationId } from "../testkit/merge/requirement";

const at: Address = { table: "documents", rowId: "documents:slots", field: "body" };
const encoder = new TextEncoder();
const ACTORS = [ACTOR, OTHER, THIRD];
const ROOT_KEYS = ["a", "b", "c"];
const INNER_KEYS = ["x", "y"];

/** A small deterministic generator, so a failing walk replays exactly. */
class Random {
  #state: number;

  constructor(seed: number) {
    this.#state = seed;
  }

  next(): number {
    this.#state = (Math.imul(this.#state, 1_103_515_245) + 12_345) >>> 0;
    return this.#state / 2 ** 32;
  }

  below(count: number): number {
    return Math.floor(this.next() * count);
  }

  pick<T>(items: readonly T[]): T {
    const item = items[this.below(items.length)];
    if (item === undefined) throw new Error("nothing to pick");
    return item;
  }
}

interface Applied {
  readonly actor: number;
  readonly counter: bigint;
  readonly height: bigint;
  /** Containers this group created, with their kind. */
  readonly containers: ReadonlyArray<{ id: Uint8Array; kind: "map" | "cell" }>;
}

interface Author {
  counter: bigint;
  /** How much of the applied log this author has applied: always a causally closed prefix. */
  view: number;
}

/**
 * One random walk of concurrent authors over a doc field — root keys, published map and cell
 * containers, reassignment of a publishing key, retractions — each group carrying a map or cell
 * requirement most of the time, with evidence that is sometimes current and sometimes stale. The
 * deployment's verdict (slot rows where they answer) is held to the folded engine's on every step.
 */
async function walk(seed: number, steps: number) {
  const random = new Random(seed);
  const host = new Host();
  const engine = new FieldEngine(0n);
  const log: Applied[] = [];
  const authors: Author[] = ACTORS.map(() => ({ counter: 0n, view: 0 }));
  /** Every assignment ever authored on a slot, by slot, for evidence. */
  const assigned = new Map<string, Uint8Array[]>();
  const slot = (container: Uint8Array | null, key: string) =>
    `${container === null ? "" : hex(container)}/${key}`;
  const note = (at: string, id: Uint8Array) => {
    const ids = assigned.get(at) ?? [];
    ids.push(id);
    assigned.set(at, ids);
  };
  const verdicts = { held: 0, refused: 0 };

  for (let step = 0; step < steps; step += 1) {
    const index = random.below(ACTORS.length);
    const actor = ACTORS[index] ?? ACTOR;
    const author = authors[index] ?? { counter: 0n, view: 0 };
    author.view = Math.min(log.length, author.view + random.below(log.length - author.view + 1));
    const visible = log.slice(0, author.view);
    const containers = visible.flatMap((group) => group.containers);
    const leaves = new Map<number, ContextLeaf>();
    for (const group of visible) {
      leaves.set(group.actor, {
        actor: ACTORS[group.actor] ?? ACTOR,
        counter: group.counter,
        height: group.height,
      });
    }

    const operations: AuthoredOperation[] = [];
    const created: Applied["containers"][number][] = [];
    const counter = author.counter;
    const own = (ordinal: number) => operationId(actor, counter, ordinal);
    const choices = 1 + random.below(3);
    for (let choice = 0; choice < choices; choice += 1) {
      const roll = random.below(10);
      if (roll < 4) {
        const key = random.pick(ROOT_KEYS);
        note(slot(null, key), own(operations.length));
        operations.push({
          type: "mapAssign",
          address: null,
          key: encoder.encode(key),
          value: { kind: "string", value: `${seed}:${step}:${choice}` },
        });
      } else if (roll < 6) {
        const kind = random.pick(["map", "cell"] as const);
        const create = own(operations.length);
        operations.push({ type: "containerCreate", kind: CONTAINER_KINDS.indexOf(kind) });
        const key = random.pick(ROOT_KEYS);
        note(slot(null, key), own(operations.length));
        operations.push({
          type: "mapAssign",
          address: null,
          key: encoder.encode(key),
          value: { kind: "container", operationId: create },
        });
        created.push({ id: create, kind });
      } else if (roll < 9 && containers.length > 0) {
        const container = random.pick(containers);
        if (container.kind === "map") {
          const key = random.pick(INNER_KEYS);
          note(slot(container.id, key), own(operations.length));
          operations.push({
            type: "mapAssign",
            address: container.id,
            key: encoder.encode(key),
            value: { kind: "string", value: `${seed}:${step}` },
          });
        } else {
          note(slot(container.id, ""), own(operations.length));
          operations.push({
            type: "cellAssign",
            address: container.id,
            value: { kind: "string", value: `${seed}:${step}` },
          });
        }
      } else if (roll === 9 && seed % 2 === 1) {
        operations.push({
          type: "mapRetract",
          address: null,
          key: encoder.encode(random.pick(ROOT_KEYS)),
        });
      }
    }
    if (operations.length === 0) continue;

    const requirements: Requirement[] = [];
    if (random.below(10) < 7) {
      const target =
        containers.length > 0 && random.below(2) === 0 ? random.pick(containers) : undefined;
      const key =
        target === undefined
          ? random.pick(ROOT_KEYS)
          : target.kind === "map"
            ? random.pick(INNER_KEYS)
            : "";
      const address = target?.id ?? null;
      const candidates = (assigned.get(slot(address, key)) ?? []).filter(
        (id) => !operationText(id).startsWith(`${hex(actor)}:${counter}:`),
      );
      const recent = candidates.at(-1);
      const evidence =
        recent === undefined || random.below(4) === 0
          ? null
          : random.below(2) === 0
            ? recent
            : random.pick(candidates);
      requirements.push({
        address,
        selector: target?.kind === "cell" ? { kind: "cell" } : { kind: "map", key },
        holds: "operation",
        operation: evidence,
      });
    }

    const authored = frame(actor, counter, [...leaves.values()], operations, requirements);
    const expected = engine.admit("doc", [authored]);
    const outcome = await push(host, authored, `${seed}:${step}`);
    if ("placed" in expected) {
      expect(outcome, `seed ${seed} step ${step}`).toBe("applied");
      engine.replay(authored.bytes.slice().buffer);
      const height = engine.height(authored.group.id);
      if (height === undefined) throw new Error("an admitted group has no height");
      log.push({ actor: index, counter, height, containers: created });
      author.counter += 1n;
      author.view = log.length;
      if (requirements.length > 0) verdicts.held += 1;
    } else if ("refused" in expected) {
      expect(outcome, `seed ${seed} step ${step}`).toBe(expected.refused);
      if (expected.refused === "requirementNotHeld") verdicts.refused += 1;
    } else {
      expect(outcome, `seed ${seed} step ${step}`).toBe("deferred");
    }
  }
  return { host, verdicts };
}

const keys = (from: number, to: number): AuthoredOperation[] =>
  Array.from({ length: to - from }, (_, index) => ({
    type: "mapAssign" as const,
    address: null,
    key: encoder.encode(`k${from + index}`),
    value: { kind: "string" as const, value: "v" },
  }));

async function effect(authored: Frame, id: string, paged = false): Promise<MergeEffect> {
  const payload = authored.bytes.slice().buffer;
  const hash = await bytesHash(payload);
  return {
    effectId: `slots:${id}`,
    actorId: authored.group.actorId,
    ...at,
    kind: "doc",
    paged,
    payload,
    hash,
    intent: { op: "merge", updateHash: hash },
  };
}

async function push(host: Host, authored: Frame, id: string, paged = false): Promise<string> {
  try {
    const pushed = await host.push([await effect(authored, id, paged)]);
    return pushed.result.outcome;
  } catch (error) {
    if (!(error instanceof ConvexError)) throw error;
    if (error.data.code === "EMBEDDED_REBASE") return "deferred";
    if (error.data.code === "EMBEDDED_INADMISSIBLE") return String(error.data.refusal);
    throw error;
  }
}

async function slotted(host: Host): Promise<boolean> {
  return await host.convex.run(async (ctx) => {
    const field = await ctx.db
      .query("fields")
      .withIndex("by_table_and_rowid_and_field", (q) =>
        q.eq("table", at.table).eq("rowId", at.rowId).eq("field", at.field),
      )
      .unique();
    return field !== null && field.slotsEpoch === field.epoch;
  });
}

describe("a map or cell requirement judged from slot rows agrees with the folded field", () => {
  test.each([2, 4, 6])(
    "walk without retractions (seed %i) is judged from rows and agrees at every step",
    async (seed) => {
      const { host, verdicts } = await walk(seed, 200);
      expect(await slotted(host)).toBe(true);
      expect(verdicts.held).toBeGreaterThan(5);
      expect(verdicts.refused).toBeGreaterThan(5);
    },
    120_000,
  );

  test.each([1, 3])(
    "walk with retractions (seed %i) agrees at every step, retracted slots folding",
    async (seed) => {
      const { verdicts } = await walk(seed, 200);
      expect(verdicts.held + verdicts.refused).toBeGreaterThan(10);
    },
    120_000,
  );
});

describe("a push whose field would project past a Convex document's bounds is refused", () => {
  test("1024 keys fit one map; the push that would make 1025 lands nothing", async () => {
    const host = new Host();
    const leaves: ContextLeaf[] = [];
    let counter = 0n;
    for (let start = 0; start < 1_020; start += 204) {
      const authored = frame(ACTOR, counter, leaves, keys(start, start + 204));
      expect(await push(host, authored, `limit:${counter}`)).toBe("applied");
      counter += 1n;
      leaves.splice(0, leaves.length, { actor: ACTOR, counter: counter - 1n, height: counter });
    }
    const groups = await host.convex.run(
      async (ctx) => (await ctx.db.query("groups").collect()).length,
    );
    const past = frame(ACTOR, counter, leaves, keys(1_020, 1_025));
    expect(await push(host, past, "limit:past")).toBe("limitExceeded");
    expect(
      await host.convex.run(async (ctx) => (await ctx.db.query("groups").collect()).length),
    ).toBe(groups);
    const fits = frame(ACTOR, counter, leaves, keys(1_020, 1_024));
    expect(await push(host, fits, "limit:fits")).toBe("applied");
  }, 120_000);

  /** Push `groups` in order as one actor's chain, each answered by its outcome. */
  async function chain(
    host: Host,
    groups: ReadonlyArray<(counter: bigint) => AuthoredOperation[]>,
    paged = false,
  ): Promise<string[]> {
    const leaves: ContextLeaf[] = [];
    const outcomes: string[] = [];
    for (const [index, operations] of groups.entries()) {
      const counter = BigInt(index);
      const authored = frame(ACTOR, counter, leaves, operations(counter));
      const outcome = await push(host, authored, `chain:${index}`, paged);
      outcomes.push(outcome);
      if (outcome !== "applied") break;
      leaves.splice(0, leaves.length, { actor: ACTOR, counter, height: counter + 1n });
    }
    return outcomes;
  }

  const batches = (to: number) =>
    Array.from(
      { length: Math.ceil(to / 204) },
      (_, index) => () => keys(index * 204, Math.min(to, (index + 1) * 204)),
    );

  // A visibility group ends a field's slot rows, so nothing bounds its pushes from above and the
  // push past the key bound lands; the row projection still answers the typed refusal.
  test("a field past a bound its slot rows no longer record reads as limitExceeded", async () => {
    const host = new Host();
    const shown = (): AuthoredOperation[] => [
      {
        type: "groupVisibilityAssign",
        groupId: operationId(ACTOR, 0n, 0).slice(0, 24),
        visible: true,
      },
    ];
    const outcomes = await chain(host, [
      batches(204)[0] ?? (() => []),
      shown,
      ...batches(1_025).slice(1),
    ]);
    expect(outcomes.every((outcome) => outcome === "applied")).toBe(true);
    expect(await slotted(host)).toBe(false);
    await expect(
      host.convex.query(api.protocol.materialize, {
        rows: [{ table: at.table, rowId: at.rowId, fields: [at.field] }],
      }),
    ).rejects.toSatisfy(
      (error: unknown) =>
        error instanceof ConvexError &&
        error.data.code === "EMBEDDED_INADMISSIBLE" &&
        error.data.refusal === "limitExceeded",
    );
  }, 120_000);

  test("a paged field is never projected into its row, so no projection bound refuses it", async () => {
    const outcomes = await chain(new Host(), batches(2_048), true);
    expect(outcomes.every((outcome) => outcome === "applied")).toBe(true);
    expect(outcomes).toHaveLength(Math.ceil(2_048 / 204));
  }, 120_000);
});

/** The queries each push of `groups` costs, the groups authored in order by one actor. */
async function queried(
  groups: ReadonlyArray<(counter: bigint) => AuthoredOperation[]>,
): Promise<number[]> {
  const host = new Host();
  const leaves: ContextLeaf[] = [];
  const queries: number[] = [];
  for (const [index, operations] of groups.entries()) {
    const counter = BigInt(index);
    const authored = frame(ACTOR, counter, leaves, operations(counter));
    queries.push((await host.push([await effect(authored, `reads:${index}`)])).cost.queries);
    leaves.splice(0, leaves.length, { actor: ACTOR, counter, height: counter + 1n });
  }
  expect(await slotted(host)).toBe(true);
  return queries;
}

/** A map created, published under `key`, and given `count` keys, all in one group. */
const published =
  (key: string, count: number) =>
  (counter: bigint): AuthoredOperation[] => [
    { type: "containerCreate", kind: CONTAINER_KINDS.indexOf("map") },
    {
      type: "mapAssign",
      address: null,
      key: encoder.encode(key),
      value: { kind: "container", operationId: operationId(ACTOR, counter, 0) },
    },
    ...keys(0, count).map((operation) => ({
      ...operation,
      address: operationId(ACTOR, counter, 0),
    })),
  ];

describe("a push reads only the slot rows that can exist, each once", () => {
  test("a new root key costs one query", async () => {
    const [, sixteen = 0, fortyEight = 0] = await queried([
      () => keys(0, 1),
      () => keys(1, 17),
      () => keys(17, 65),
    ]);
    expect(fortyEight - sixteen).toBeLessThanOrEqual(48 - 16);
  });

  test("a key of a map its own group created costs no query", async () => {
    const [, sixteen, fortyEight] = await queried([
      () => keys(0, 1),
      published("m16", 16),
      published("m48", 48),
    ]);
    expect(fortyEight).toBe(sixteen);
  });
});
