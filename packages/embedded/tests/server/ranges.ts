import { ConvexError } from "convex/values";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

import { FOLD_EVERY_HEIGHT, FOLD_GROUP_OPERATIONS } from "../../src/component/merge/field";
import { FieldEngine } from "../../src/component/merge/engine";
import { Order } from "../../src/component/merge/order";
import { WALKED } from "../../src/component/merge/slots";
import { bytesHash } from "../../src/lib/hash";
import type { ContextLeaf } from "../../src/merge/clock";
import { ROOT, encodeScalarText, operationText, type Frame } from "../../src/merge/frame";
import { concat, hex } from "../../src/merge/identity";
import { CONTAINER_KINDS, type AuthoredOperation } from "../../src/merge/operation";
import type { Boundary, Requirement } from "../../src/merge/requirement";
import { State, type Slot } from "../../src/merge/state";
import { Host, type Address, type Cost, type MergeEffect } from "../testkit/hosted";
import { ACTOR, LOW, OTHER, THIRD, frame, operationId } from "../testkit/merge/requirement";

const at: Address = { table: "documents", rowId: "documents:ranges", field: "body" };
const encoder = new TextEncoder();
const ACTORS = [ACTOR, OTHER, THIRD];
const ROOT_KEYS = ["a", "b", "c"];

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

type Kind = "sequence" | "text";

/** An ordered container as the walk knows it: identities by their text spelling. */
interface Ordered {
  readonly id: Uint8Array;
  readonly kind: Kind;
  /** Elements (sequence) or scalars (text) ever introduced. */
  readonly items: Map<string, Uint8Array>;
  /** Placements (sequence) ever authored, which a sequence range's members and anchors name. */
  readonly placements: Map<string, Uint8Array>;
}

interface Applied {
  readonly actor: number;
  readonly counter: bigint;
  readonly height: bigint;
  readonly frame: Frame;
}

const scalar = (operation: Uint8Array, offset: number) =>
  concat(operation, Uint8Array.of(offset >> 8, offset & 0xff));

async function effect(authored: Frame, id: string): Promise<MergeEffect> {
  const payload = authored.bytes.slice().buffer;
  const hash = await bytesHash(payload);
  return {
    effectId: `ranges:${id}`,
    actorId: authored.group.actorId,
    ...at,
    kind: "doc",
    payload,
    hash,
    intent: { op: "merge", updateHash: hash },
  };
}

async function push(host: Host, authored: Frame, id: string): Promise<string> {
  try {
    return (await host.push([await effect(authored, id)])).result.outcome;
  } catch (error) {
    if (!(error instanceof ConvexError)) throw error;
    if (error.data.code === "EMBEDDED_REBASE") return "deferred";
    if (error.data.code === "EMBEDDED_INADMISSIBLE") return String(error.data.refusal);
    throw error;
  }
}

/**
 * One random walk of concurrent authors over sequences and texts published under root keys —
 * inserts, moves, retractions, republication of a key, and with `retracting` a retracted key —
 * each group carrying an element, sequence-range or text-range requirement most of the time, its
 * members read from the author's view or from the whole field, sometimes perturbed. The
 * deployment's verdict is held to the folded engine's on every step. A group no author sees pads
 * the field first, so its checkpoint is past what the deployment would rather fold and every
 * requirement is judged from the order.
 */
async function walk(seed: number, steps: number, retracting: boolean) {
  const random = new Random(seed);
  const host = new Host();
  const engine = new FieldEngine(0n);
  const pad = frame(
    LOW,
    0n,
    [],
    [
      {
        type: "mapAssign",
        address: null,
        key: encoder.encode("pad"),
        value: { kind: "string", value: "p".repeat(48 * 1024) },
      },
    ],
  );
  expect(await push(host, pad, `${seed}:pad`)).toBe("applied");
  engine.replay(pad.bytes.slice().buffer);
  await host.fold(at);
  const log: Applied[] = [];
  const authors = ACTORS.map(() => ({ counter: 0n, view: 0 }));
  const containers: Ordered[] = [];
  const verdicts = { held: 0, refused: 0 };

  const holders = (frames: readonly Frame[], container: Ordered, slot: Slot) =>
    new State({
      epoch: "0",
      containers: [{ id: ROOT, kind: "map" }],
      groups: frames.map((each) => each.group),
    }).holders(
      frames.map((each) => each.group.id),
      operationText(container.id),
      slot,
    );

  for (let step = 0; step < steps; step += 1) {
    const index = random.below(ACTORS.length);
    const actor = ACTORS[index] ?? ACTOR;
    const author = authors[index] ?? { counter: 0n, view: 0 };
    author.view = Math.min(log.length, author.view + random.below(log.length - author.view + 1));
    const visible = log.slice(0, author.view);
    const seen = new Set(visible.map(({ frame }) => frame.group.id));
    const known = containers.filter((container) =>
      seen.has(operationText(container.id).replace(/:\d+$/, "")),
    );
    const leaves = new Map<number, ContextLeaf>();
    for (const group of visible) {
      leaves.set(group.actor, {
        actor: ACTORS[group.actor] ?? ACTOR,
        counter: group.counter,
        height: group.height,
      });
    }

    const counter = author.counter;
    const operations: AuthoredOperation[] = [];
    const own = () => operationId(actor, counter, operations.length);
    const created: Ordered[] = [];
    const introduced: Array<() => void> = [];
    const choices = 1 + random.below(3);
    for (let choice = 0; choice < choices; choice += 1) {
      const roll = random.below(10);
      if (roll < 2 || known.length === 0) {
        const kind = random.pick(["sequence", "text"] as const);
        const id = own();
        operations.push({ type: "containerCreate", kind: CONTAINER_KINDS.indexOf(kind) });
        operations.push({
          type: "mapAssign",
          address: null,
          key: encoder.encode(random.pick(ROOT_KEYS)),
          value: { kind: "container", operationId: id },
        });
        created.push({ id, kind, items: new Map(), placements: new Map() });
      } else if (roll === 2 && retracting) {
        operations.push({
          type: "mapRetract",
          address: null,
          key: encoder.encode(random.pick(ROOT_KEYS)),
        });
      } else {
        const container = random.pick(known);
        const items = [...container.items.values()];
        const edit = random.below(10);
        if (container.kind === "sequence") {
          const placements = [...container.placements.values()];
          if (edit < 6 || items.length === 0) {
            const id = own();
            operations.push({
              type: "sequenceInsert",
              address: container.id,
              after: placements.length === 0 || edit === 0 ? null : random.pick(placements),
              value: { kind: "string", value: `${seed}:${step}` },
            });
            introduced.push(() => {
              container.items.set(operationText(id), id);
              container.placements.set(operationText(id), id);
            });
          } else if (edit < 8) {
            const id = own();
            operations.push({
              type: "sequenceMove",
              address: container.id,
              elementId: random.pick(items),
              after: random.below(3) === 0 ? null : random.pick(placements),
            });
            introduced.push(() => container.placements.set(operationText(id), id));
          } else {
            operations.push({
              type: "sequenceRetract",
              address: container.id,
              elementId: random.pick(items),
            });
          }
        } else if (edit < 7 || items.length === 0) {
          const id = own();
          const text = "xyz".slice(0, 1 + random.below(3));
          operations.push({
            type: "textInsert",
            address: container.id,
            after: items.length === 0 || edit === 0 ? null : random.pick(items),
            text: encoder.encode(text),
          });
          introduced.push(() => {
            for (let offset = 0; offset < text.length; offset += 1) {
              const each = scalar(id, offset);
              container.items.set(encodeScalarText(each), each);
            }
          });
        } else {
          operations.push({
            type: "textRetract",
            address: container.id,
            scalarIds: [...new Set([random.pick(items), random.pick(items)])].toSorted((l, r) =>
              hex(l) < hex(r) ? -1 : 1,
            ),
          });
        }
      }
    }

    const requirements: Requirement[] = [];
    if (known.length > 0 && random.below(10) < 8) {
      const container = random.pick(known);
      const frames =
        random.below(3) === 0 ? log.map((each) => each.frame) : visible.map((each) => each.frame);
      const anchors = container.kind === "sequence" ? container.placements : container.items;
      const boundary = (side: "from" | "to"): Boundary => {
        const pool = [...anchors.values()];
        if (pool.length === 0 || random.below(3) === 0)
          return side === "from"
            ? { affinity: "left", anchor: "start" }
            : { affinity: "right", anchor: "end" };
        return { affinity: random.pick(["left", "right"] as const), anchor: random.pick(pool) };
      };
      if (container.kind === "sequence" && random.below(3) === 0 && container.items.size > 0) {
        const element = random.pick([...container.items.values()]);
        const current = holders(frames, container, {
          kind: "element",
          element: operationText(element),
        });
        const evidence = current?.[0];
        requirements.push({
          address: container.id,
          selector: { kind: "element", element },
          holds: "operation",
          operation:
            evidence === undefined || random.below(5) === 0
              ? null
              : (container.placements.get(evidence) ?? null),
        });
      } else {
        const from = boundary("from");
        const to = boundary("to");
        const spell = (b: Boundary) =>
          typeof b.anchor === "string"
            ? b.anchor
            : container.kind === "sequence"
              ? operationText(b.anchor)
              : encodeScalarText(b.anchor);
        const kind = container.kind === "sequence" ? "sequenceRange" : "textRange";
        const current =
          holders(frames, container, {
            kind,
            from: { affinity: from.affinity, anchor: spell(from) },
            to: { affinity: to.affinity, anchor: spell(to) },
          }) ?? [];
        const members = current.flatMap((member) => {
          const bytes = anchors.get(member);
          return bytes === undefined ? [] : [bytes];
        });
        if (members.length > 0 && random.below(5) === 0)
          members.splice(random.below(members.length), 1);
        if (members.length <= 64)
          requirements.push({
            address: container.id,
            selector: { kind, from, to },
            holds: "members",
            members,
          });
      }
    }

    const authored = frame(actor, counter, [...leaves.values()], operations, requirements);
    const expected = engine.admit("doc", [authored]);
    // Folds land at drawn points, so a requirement is judged on an arena and a tail of any length.
    if (log.length > 0 && random.below(6) === 0) await host.fold(at);
    const outcome = await push(host, authored, `${seed}:${step}`);
    if ("placed" in expected) {
      expect(outcome, `seed ${seed} step ${step}`).toBe("applied");
      engine.replay(authored.bytes.slice().buffer);
      const height = engine.height(authored.group.id) ?? 0n;
      log.push({ actor: index, counter, height, frame: authored });
      containers.push(...created);
      for (const introduce of introduced) introduce();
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
  return verdicts;
}

describe("an element or range requirement pushed to the deployment agrees with the fold", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  test.each([2, 4, 6])(
    "walk without retracted keys (seed %i)",
    async (seed) => {
      const verdicts = await walk(seed, 160, false);
      expect(verdicts.held).toBeGreaterThan(5);
      expect(verdicts.refused).toBeGreaterThan(5);
    },
    180_000,
  );

  test.each([1, 3])(
    "walk with retracted keys (seed %i)",
    async (seed) => {
      const verdicts = await walk(seed, 160, true);
      expect(verdicts.held + verdicts.refused).toBeGreaterThan(10);
    },
    180_000,
  );
});

type Shape = "text" | "sequence" | "element";

/**
 * What one requirement on a container published under `t` costs the push that states it, beside
 * `others` other containers of its kind (`field`) or after `others` of its own operations inserted
 * and retracted away from what it names (`history`). Every seed group has the same size, so what
 * differs between two sizes is the field and the history, never the group that is judged.
 */
async function judged(
  shape: Shape,
  grow: "field" | "history",
  others: number,
  tail = 0,
): Promise<Cost> {
  // Folds run only where this calls one: the scheduler's are held by fake timers.
  const host = new Host();
  const leaves: ContextLeaf[] = [];
  let counter = 0n;
  const commit = async (operations: AuthoredOperation[], requirements: Requirement[] = []) => {
    const authored = frame(ACTOR, counter, leaves, operations, requirements);
    const pushed = await host.push([await effect(authored, `cost:${counter}`)]);
    expect(pushed.result.outcome).toBe("applied");
    leaves.splice(0, leaves.length, { actor: ACTOR, counter, height: counter + 1n });
    counter += 1n;
    return pushed.cost;
  };
  const text = shape === "text";
  const kind = CONTAINER_KINDS.indexOf(text ? "text" : "sequence");
  const content = (address: Uint8Array, after: Uint8Array | null): AuthoredOperation =>
    text
      ? { type: "textInsert", address, after, text: encoder.encode("abcdefgh") }
      : { type: "sequenceInsert", address, after, value: { kind: "string", value: "v" } };
  const target = operationId(ACTOR, 0n, 0);
  const inserted = operationId(ACTOR, 0n, 2);
  await commit([
    { type: "containerCreate", kind },
    {
      type: "mapAssign",
      address: null,
      key: encoder.encode("t"),
      value: { kind: "container", operationId: target },
    },
    content(target, null),
  ]);
  const history = (): AuthoredOperation[] => {
    const operations: AuthoredOperation[] = [];
    for (let each = 0; each < 16; each += 1) {
      const id = operationId(ACTOR, counter, operations.length);
      operations.push(content(target, null));
      operations.push(
        text
          ? {
              type: "textRetract",
              address: target,
              scalarIds: Array.from({ length: 8 }, (_, offset) => scalar(id, offset)),
            }
          : { type: "sequenceRetract", address: target, elementId: id },
      );
    }
    return operations;
  };
  for (let start = 0; start < others; start += 16) {
    if (grow === "history") {
      await commit(history());
      continue;
    }
    // Each batch is published under a map of its own: a projected object holds at most 1024 keys.
    const group = operationId(ACTOR, counter, 0);
    const operations: AuthoredOperation[] = [
      { type: "containerCreate", kind: CONTAINER_KINDS.indexOf("map") },
      {
        type: "mapAssign",
        address: null,
        key: encoder.encode(`g${start}`),
        value: { kind: "container", operationId: group },
      },
    ];
    for (let each = start; each < Math.min(others, start + 16); each += 1) {
      const id = operationId(ACTOR, counter, operations.length);
      operations.push(
        { type: "containerCreate", kind },
        {
          type: "mapAssign",
          address: group,
          key: encoder.encode(`o${each}`),
          value: { kind: "container", operationId: id },
        },
        content(id, null),
      );
    }
    await commit(operations);
  }
  const requirement: Requirement =
    shape === "element"
      ? {
          address: target,
          selector: { kind: "element", element: inserted },
          holds: "operation",
          operation: inserted,
        }
      : {
          address: target,
          selector: {
            kind: text ? "textRange" : "sequenceRange",
            from: { affinity: "right", anchor: text ? scalar(inserted, 0) : inserted },
            to: { affinity: "left", anchor: text ? scalar(inserted, 7) : inserted },
          },
          holds: "members",
          members: text
            ? Array.from({ length: 8 }, (_, offset) => scalar(inserted, offset))
            : [inserted],
        };
  // Filler commits past the fold threshold, then a fold: the tail is empty at every size, so what
  // differs is the arena alone.
  await host.fold(at);
  for (let filler = 0; filler < 4; filler += 1) {
    await commit([
      {
        type: "mapAssign",
        address: null,
        key: encoder.encode("f"),
        value: { kind: "string", value: `${filler}` },
      },
    ]);
  }
  await host.fold(at);
  // An unfolded tail the requirement's container holds, judged on top of the arena: `tail` groups
  // each one operation short of what schedules a fold, inserts and retractions at its start.
  for (let each = 0; each < tail; each += 1) {
    const operations: AuthoredOperation[] = [];
    while (operations.length < FOLD_GROUP_OPERATIONS - 1) {
      const id = operationId(ACTOR, counter, operations.length);
      operations.push(content(target, null));
      if (operations.length < FOLD_GROUP_OPERATIONS - 1)
        operations.push(
          text
            ? {
                type: "textRetract",
                address: target,
                scalarIds: Array.from({ length: 8 }, (_, offset) => scalar(id, offset)),
              }
            : { type: "sequenceRetract", address: target, elementId: id },
        );
    }
    await commit(operations);
  }
  return await commit([content(target, text ? scalar(inserted, 7) : inserted)], [requirement]);
}

/**
 * An element or range requirement is judged from its container's order in the arena and the
 * bounded tail: what it reads follows the order's depth, a logarithmic factor, never the field or
 * the container's history. Ten times the containers or the history may add a directory or order
 * page; it never adds what the field or the history holds.
 */
describe("an element or range requirement costs what it names, not the field or its history", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  // The longest tail a writer leaves unfolded: a group at a `FOLD_EVERY_HEIGHT` multiple or of
  // `FOLD_GROUP_OPERATIONS` schedules a fold, so at most one short of each.
  const FULL = Number(FOLD_EVERY_HEIGHT) - 1;
  test.each([
    ["text", 0],
    ["sequence", 0],
    ["text", FULL],
    ["sequence", FULL],
  ] as const)(
    "%s requirement over an unfolded tail of %i groups, history 480 vs 4800",
    async (shape, tail) => {
      const small = await judged(shape, "history", 480, tail);
      const large = await judged(shape, "history", 4_800, tail);
      console.table({ shape, tail, small, large });
      expect(large.documentsRead).toBeLessThanOrEqual(
        Math.ceil((small.documentsRead * Math.log(4_800)) / Math.log(480)),
      );
      expect(large.bytesRead).toBeLessThanOrEqual(
        (small.bytesRead * 1.5 * Math.log(4_800)) / Math.log(480),
      );
    },
    180_000,
  );

  const shapes: readonly Shape[] = ["text", "sequence", "element"];
  for (const shape of shapes) {
    for (const grow of ["field", "history"] as const) {
      const [one, ten] = [480, 4_800];
      test(`${shape} requirement, ${grow} ${one} vs ${ten}`, async () => {
        const small = await judged(shape, grow, one);
        const large = await judged(shape, grow, ten);
        console.table({ shape, grow, small, large });
        // The order's depth grows with the log of what it holds: ln(4800) / ln(480) = 1.37.
        expect(large.documentsRead).toBeLessThanOrEqual(
          Math.ceil((small.documentsRead * Math.log(ten)) / Math.log(one)),
        );
        // Arena pages fill as the tree grows, so bytes carry a margin over the same log bound.
        expect(large.bytesRead).toBeLessThanOrEqual(
          (small.bytesRead * 1.5 * Math.log(ten)) / Math.log(one),
        );
        expect(large.documentsWritten).toBe(small.documentsWritten);
      }, 180_000);
    }
  }
});

/**
 * A text field holding one eight-scalar insertion and a pad of `pad` bytes, folded, and the
 * bytes its checkpoint holds.
 */
async function padded(pad: number) {
  const host = new Host();
  const target = operationId(ACTOR, 0n, 0);
  const inserted = operationId(ACTOR, 0n, 2);
  const created = frame(
    ACTOR,
    0n,
    [],
    [
      { type: "containerCreate", kind: CONTAINER_KINDS.indexOf("text") },
      {
        type: "mapAssign",
        address: null,
        key: encoder.encode("t"),
        value: { kind: "container", operationId: target },
      },
      { type: "textInsert", address: target, after: null, text: encoder.encode("abcdefgh") },
    ],
  );
  const padding = frame(
    ACTOR,
    1n,
    [{ actor: ACTOR, counter: 0n, height: 1n }],
    [
      {
        type: "mapAssign",
        address: null,
        key: encoder.encode("pad"),
        value: { kind: "string", value: "p".repeat(pad) },
      },
    ],
  );
  expect(await push(host, created, "pad:0")).toBe("applied");
  expect(await push(host, padding, "pad:1")).toBe("applied");
  // Fillers, so the tail is long enough to fold.
  for (const counter of [2n, 3n]) {
    const filler = frame(
      ACTOR,
      counter,
      [{ actor: ACTOR, counter: counter - 1n, height: counter }],
      [
        {
          type: "mapAssign",
          address: null,
          key: encoder.encode("f"),
          value: { kind: "string", value: `${counter}` },
        },
      ],
    );
    expect(await push(host, filler, `pad:${counter}`)).toBe("applied");
  }
  await host.fold(at);
  const fieldId = await host.fieldId(at);
  const bytes = await host.convex.run(async (ctx) => {
    const [checkpoint] = await ctx.db
      .query("checkpoints")
      .withIndex("by_fieldid_and_epoch_and_throughcursor", (q) =>
        q.eq("fieldId", fieldId).eq("epoch", 0),
      )
      .order("desc")
      .take(1);
    return checkpoint?.bytes ?? 0;
  });
  /** The verdicts on a text-range requirement missing one member, then one holding them all. */
  const verdicts = async () => {
    const seen = [{ actor: ACTOR, counter: 3n, height: 4n }];
    const members = Array.from({ length: 8 }, (_, offset) => scalar(inserted, offset));
    const requirement = (named: Uint8Array[]): Requirement => ({
      address: target,
      selector: {
        kind: "textRange",
        from: { affinity: "right", anchor: scalar(inserted, 0) },
        to: { affinity: "left", anchor: scalar(inserted, 7) },
      },
      holds: "members",
      members: named,
    });
    const edit: AuthoredOperation = {
      type: "textInsert",
      address: target,
      after: scalar(inserted, 7),
      text: encoder.encode("i"),
    };
    return [
      await push(host, frame(ACTOR, 4n, seen, [edit], [requirement(members.slice(1))]), "pad:4"),
      await push(host, frame(ACTOR, 4n, seen, [edit], [requirement(members)]), "pad:5"),
    ];
  };
  return { bytes, verdicts };
}

/**
 * A field whose checkpoint holds at most `WALKED` bytes has its element and range requirements
 * judged by folding it, and one past that from its order; both give every requirement one verdict.
 */
describe("a range requirement walks the order exactly past WALKED checkpoint bytes", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.restoreAllMocks();
    vi.useRealTimers();
  });

  test("a checkpoint at WALKED folds, one byte past walks, and both judge alike", async () => {
    // The checkpoint grows byte for byte with the pad, so one probe finds the pad that meets it.
    const probe = 20_000;
    const pad = probe + WALKED - (await padded(probe)).bytes;
    const walked = vi.spyOn(Order.prototype, "holders");
    const results = [];
    for (const size of [pad, pad + 1]) {
      const field = await padded(size);
      walked.mockClear();
      const verdicts = await field.verdicts();
      results.push({ bytes: field.bytes, walks: walked.mock.calls.length, verdicts });
    }
    expect(results).toEqual([
      { bytes: WALKED, walks: 0, verdicts: ["requirementNotHeld", "applied"] },
      { bytes: WALKED + 1, walks: 2, verdicts: ["requirementNotHeld", "applied"] },
    ]);
  }, 180_000);
});
