import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import type { FunctionReturnType } from "convex/server";
import { afterEach, beforeEach, expect, test, vi } from "vitest";

import { api, internal } from "../../src/component/_generated/api";
import { Fields } from "../../src/component/merge/field";
import { bytesHash } from "../../src/lib/hash";
import { IMAGE_FLOOR_BYTES } from "../../src/component/bounds";
import { Clock } from "../../src/merge/clock";
import { Frame } from "../../src/merge/frame";
import { hex, unhex } from "../../src/merge/identity";
import type { StoreSchema } from "../../src/storage/types";
import { Host } from "../testkit/hosted";
import { delivery, settings } from "../testkit/merge/history";
import { placement } from "../testkit/merge/placement";
import { nativeModule, openNativeStore, pageWrite, type PulledField } from "../testkit/native";
import { temporaryPath } from "../testkit/runtime";
import { groupId } from "../testkit/typist";

// Images and collection run only where a case runs them.
beforeEach(() => {
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
});

const TABLE = "roots";
const ROW = "row-1";

const schema: StoreSchema = {
  hash: "7".repeat(64),
  tables: [
    {
      name: TABLE,
      placement: "replicated",
      columns: [],
      indexes: [],
      mergeFields: [
        { field: "doc", kind: "doc", projection: { type: "any" } },
        { field: "text", kind: "text" },
        { field: "count", kind: "count" },
        { field: "set", kind: "set", member: { type: "any" } },
      ],
    },
  ],
};

type Kind = PulledField["kind"];
type Effect = PulledField["effects"][number];
type Wired = {
  effectId: string;
  cursor: string;
  bytes: ArrayBuffer;
  hash: string;
  learned?: ArrayBuffer;
};

const wire = (effect: Wired): Effect => ({
  effectId: effect.effectId,
  cursor: effect.cursor,
  payload: hex(new Uint8Array(effect.bytes)),
  hash: effect.hash,
  ...(effect.learned === undefined ? {} : { learned: hex(new Uint8Array(effect.learned)) }),
});

/**
 * A value as JSON with every object's own keys sorted: equal values spell it alike. A value JSON
 * cannot spell (NaN, an infinity, negative zero, an int64, bytes) is spelled by its kind and bits.
 */
function canonical(value: unknown): string {
  return JSON.stringify(value, (_, held: unknown) =>
    typeof held === "number" && (!Number.isFinite(held) || Object.is(held, -0))
      ? `float:${String(Object.is(held, -0) ? "-0" : held)}`
      : typeof held === "bigint"
        ? `int64:${held}`
        : held instanceof ArrayBuffer
          ? `bytes:${hex(new Uint8Array(held))}`
          : held !== null && typeof held === "object" && !Array.isArray(held)
            ? Object.fromEntries(
                Object.keys(held)
                  .toSorted()
                  .map((key) => [key, (held as Record<string, unknown>)[key]]),
              )
            : held,
  );
}

/** The id a pull gives a row the deployment holds as `hosted`, as the store derives it. */
async function pulledId(table: string, hosted: string): Promise<string> {
  const digest = await globalThis.crypto.subtle.digest(
    "SHA-256",
    new TextEncoder().encode(`embedded:projection-local-id\u0000${table}\u0000${hosted}`),
  );
  return `${table}|${hex(new Uint8Array(digest).slice(0, 16))}`;
}

/** A deployment holding one field of `kind`, its history pushed one group a commit and folded. */
class Deployment {
  readonly host = new Host();

  constructor(readonly kind: Kind) {}

  get at() {
    return { table: TABLE, rowId: ROW, field: this.kind };
  }

  /** Push `frames` one group a commit, numbering their effects from `from`. */
  async push(frames: readonly Uint8Array[], from = 0) {
    for (const [offset, frame] of frames.entries()) {
      const index = from + offset;
      const payload = frame.slice().buffer;
      const hash = await bytesHash(payload);
      const actor = Frame.decode(frame).actor;
      await this.host.push([
        {
          effectId: `effect-${index}`,
          actorId: hex(actor),
          ...this.at,
          kind: this.kind,
          payload,
          hash,
          intent: { op: "merge", updateHash: hash },
        },
      ]);
    }
  }

  /**
   * Write the field's state image at its checkpoint and collect the log below it. Nothing runs on
   * a schedule here, so the image stands where a case draws it.
   */
  async image() {
    const fieldId = await this.host.fieldId(this.at);
    await this.host.convex.mutation(internal.protocol.image, { fieldId });
    await this.host.convex.mutation(internal.protocol.collect, { fieldId, limit: 4096 });
  }

  /** Whether the field's newest checkpoint stands on a state image. */
  async imaged(): Promise<boolean> {
    return await this.host.convex.run(async (ctx) => {
      const fields = new Fields(ctx);
      const field = await fields.read(this.at);
      return field !== null && (await fields.checkpoint(field))?.image !== undefined;
    });
  }

  /**
   * The field as the deployment folds it from its whole history, spelled by {@link canonical}
   * inside the transaction: a value crossing out of it loses an own `__proto__` key.
   */
  async value(): Promise<string> {
    return await this.host.convex.run(async (ctx) => {
      const fields = new Fields(ctx);
      const field = await fields.read(this.at);
      if (field === null) throw new Error("the deployment holds no field");
      return canonical(this.host.logged(field._id).materialize(this.kind));
    });
  }

  async #causal(cursor: string | null): Promise<Effect[]> {
    const effects: Effect[] = [];
    for (let next = cursor; ;) {
      const page = await this.host.convex.query(api.protocol.causalRead, {
        ...this.at,
        cursor: next,
      });
      if ("kind" in page) throw new Error("a causal read went stale");
      effects.push(...page.effects.map(wire));
      if (page.isDone) return effects;
      next = page.continueCursor;
    }
  }

  /**
   * What a replica that never held the field pulls, read through the deployment's own pull
   * endpoints the way the driver pages them: the state image the first causal answer offers and
   * the effects past it, or the log from its start when there is none; with `history`, the whole
   * log the deployment applied from its first effect.
   */
  async pull(history = false): Promise<PulledField> {
    const [synced] = await this.host.convex.query(api.protocol.sync, {
      rows: [{ table: TABLE, rowId: ROW, fields: [this.kind] }],
    });
    const lineage = synced?.fields[0]?.lineage;
    if (lineage === undefined) throw new Error("the deployment names no lineage");
    const page = {
      table: TABLE,
      serverId: ROW,
      row: JSON.stringify({ _id: ROW, _creationTime: 1 }),
      field: this.kind,
      kind: this.kind,
      lineage,
    };
    const first = await this.host.convex.query(api.protocol.causalRead, {
      ...this.at,
      cursor: null,
    });
    const checkpoint = first.checkpoint;
    if (history || checkpoint === undefined) {
      // Collection takes the log below the image's cut, so the whole history is the host's.
      const effects = history
        ? this.host.log(await this.host.fieldId(this.at)).map(wire)
        : await this.#causal(null);
      return { ...page, checkpoint: null, effects, acceptedCursor: effects.at(-1)?.cursor };
    }
    const checkpointId = await this.host.convex.run(async (ctx) => {
      const id = ctx.db.normalizeId("blobs", checkpoint.id);
      if (id === null) throw new Error("the manifest names no checkpoint");
      return id;
    });
    const chunks: Uint8Array[] = [];
    const effects: Effect[] = [];
    for (let cursor: string | null = null; ;) {
      const read: FunctionReturnType<typeof api.protocol.checkpointRead> =
        await this.host.convex.query(api.protocol.checkpointRead, {
          ...this.at,
          checkpointId,
          cursor,
        });
      if ("kind" in read) throw new Error("a checkpoint read went stale");
      expect(read.checkpoint).toEqual(checkpoint);
      for (const chunk of read.chunks) chunks.push(new Uint8Array(chunk.bytes));
      effects.push(...read.effects.map(wire));
      if (read.isDone) break;
      cursor = read.continueCursor;
    }
    const bytes = new Uint8Array(chunks.reduce((total, chunk) => total + chunk.length, 0));
    let at = 0;
    for (const chunk of chunks) {
      bytes.set(chunk, at);
      at += chunk.length;
    }
    expect(await bytesHash(bytes.slice().buffer)).toBe(checkpoint.hash);
    return {
      ...page,
      checkpoint: {
        bytes: hex(bytes),
        hash: checkpoint.hash,
        ...(checkpoint.throughCursor === undefined
          ? {}
          : { throughCursor: checkpoint.throughCursor }),
      },
      effects,
      acceptedCursor: effects.at(-1)?.cursor ?? checkpoint.throughCursor,
    };
  }
}

/** A replica that pulls `page` into a fresh store at `path`, and the field's value there. */
async function replica(path: string, page: PulledField, kind: Kind): Promise<unknown> {
  const store = await openNativeStore(nativeModule().Store, path);
  await store.setup(schema);
  pageWrite(store, page);
  const value = await store.merge.value.read({
    table: TABLE,
    rowId: await pulledId(TABLE, ROW),
    field: kind,
  });
  await store.close();
  return value;
}

/** The same store reopened: what hydrating its stored field reads. */
async function reopened(path: string, kind: Kind): Promise<unknown> {
  const store = await openNativeStore(nativeModule().Store, path);
  await store.setup(schema);
  const value = await store.merge.value.read({
    table: TABLE,
    rowId: await pulledId(TABLE, ROW),
    field: kind,
  });
  await store.close();
  return value;
}

/**
 * Any drawn history of any field kind, pushed to a deployment one group a commit and folded until
 * it stands on a state image: a replica that pulls the field through the deployment's own pull
 * endpoints (the image's chunks, then the effects past it with what their witnesses name below
 * the cut) reads what a replica pulling the whole log reads and what the deployment folds, and
 * reads it again once reopened, hydrating from the image, what it learned and the effects.
 */
test("a replica pulling a field's state image reads what its whole history reads", async () => {
  let imaged = 0;
  let learned = 0;
  await hegel.testAsync(async (tc) => {
    const { kind, frames } = delivery(tc, true);
    const ordered = placement(frames.map((frame) => Frame.decode(frame))).map(
      ({ frame }) => frame.bytes,
    );
    if (ordered.length === 0) return;
    const cut = tc.draw(gs.integers({ minValue: 0, maxValue: ordered.length }));
    const deployment = new Deployment(kind);
    await deployment.push(ordered.slice(0, cut));
    if (cut > 0) await deployment.image();
    await deployment.push(ordered.slice(cut), cut);
    const image = await deployment.pull();
    const whole = await deployment.pull(true);
    const expected = await deployment.value();
    // The device's value read does not decode a key Convex reserves (`$…`).
    if (/"\$[^"]*":/.test(expected)) return;
    const path = temporaryPath("pull-image");
    expect(canonical(await replica(temporaryPath("pull-history"), whole, kind))).toBe(expected);
    expect(canonical(await replica(path, image, kind))).toBe(expected);
    expect(canonical(await reopened(path, kind))).toBe(expected);
    if (image.checkpoint !== null && (await deployment.imaged())) imaged += 1;
    learned += image.effects.filter((effect) => effect.learned !== undefined).length;
  }, settings(60));
  console.info(JSON.stringify({ imaged, learned }));
  expect(imaged).toBeGreaterThan(0);
}, 1_200_000);

const WRITERS = [unhex("ab".repeat(16)), unhex("cd".repeat(16)), unhex("ef".repeat(16))];
const KEYS = 8;
/** A value about a kilobyte long, so a few rounds of overwrites pass the image floor. */
const VALUE = "v".repeat(1024);

/** Three writers each overwriting the same keys `rounds` times from round `from`, a group each. */
class Overwrites {
  readonly #clock = new Clock(new Uint8Array(32));
  readonly #counters = WRITERS.map(() => 0n);
  #round = 0;

  rounds(count: number): Uint8Array[] {
    const frames: Uint8Array[] = [];
    for (const until = this.#round + count; this.#round < until; this.#round += 1) {
      for (const [writer, actor] of WRITERS.entries()) {
        const counter = this.#counters[writer] ?? 0n;
        this.#counters[writer] = counter + 1n;
        const frame = new Frame(
          {
            groupId: groupId(actor, counter),
            authorContextRoot: unhex(this.#clock.root),
            witness: this.#clock.witness(hex(actor)),
          },
          Array.from({ length: KEYS }, (_, key) => ({
            type: "mapAssign" as const,
            address: null,
            key: new TextEncoder().encode(`k${key}`),
            value: { kind: "string" as const, value: `${this.#round}:${writer}:${VALUE}` },
          })),
        );
        if (this.#clock.advance(frame.group, frame.root, frame.witness) === undefined)
          throw new Error("the group did not place");
        frames.push(frame.bytes);
      }
    }
    return frames;
  }
}

/** What a cold pull read: the image and the effects past it, as bytes, and what the device spent. */
interface Cold {
  readonly image: number;
  readonly effects: number;
  readonly learned: number;
  readonly allocated: number;
}

function cold(page: PulledField, allocated: number): Cold {
  return {
    image: (page.checkpoint?.bytes.length ?? 0) / 2,
    effects: page.effects.reduce((total, effect) => total + effect.payload.length / 2, 0),
    learned: page.effects.reduce((total, effect) => total + (effect.learned?.length ?? 0) / 2, 0),
    allocated,
  };
}

/** A replica's store pulling `page`, and what writing it allocated. */
async function pulled(path: string, page: PulledField): Promise<number> {
  const { Heap } = nativeModule() as unknown as { Heap: { read(): { allocated: number } } };
  const store = await openNativeStore(nativeModule().Store, path);
  await store.setup(schema);
  const before = Heap.read().allocated;
  pageWrite(store, page);
  const allocated = Heap.read().allocated - before;
  await store.close();
  return allocated;
}

/**
 * A cold pull costs the state a field holds and at most the image floor of history past it, never
 * the history behind it: a document whose writers overwrite the same keys ten times as often pulls
 * an image of the same size, effects within the floor past it, and costs the device the same. And
 * a replica that pulled the field early, handed the later image as a replica far behind is,
 * rebases onto it and reads what the deployment holds, again once reopened. Counted at 1x and 10x
 * of the history at a fixed state.
 */
test("a cold pull costs the state and the floor past it, never the history behind it", async () => {
  const frame = new Overwrites().rounds(1)[0]?.length ?? 0;
  // A round pushed past the last fold: the pull carries it beside the image.
  const measure = async (rounds: number) => {
    const deployment = new Deployment("doc");
    const writers = new Overwrites();
    await deployment.push(writers.rounds(rounds));
    await deployment.image();
    await deployment.push(writers.rounds(1), 3 * rounds);
    return deployment;
  };
  const base = await measure(8);
  const basePage = await base.pull();
  const baseCost = cold(basePage, await pulled(temporaryPath("cold-base"), basePage));
  const history = await measure(80);
  const historyPage = await history.pull();
  const historyCost = cold(historyPage, await pulled(temporaryPath("cold-history"), historyPage));
  console.info(JSON.stringify({ base: baseCost, history: historyCost, frame }));
  expect(historyPage.checkpoint).not.toBeNull();
  expect(historyCost.effects).toBeGreaterThan(0);
  expect(historyCost.image).toBeLessThanOrEqual(baseCost.image + 64);
  for (const spent of [baseCost, historyCost]) {
    expect(spent.effects).toBeLessThanOrEqual(Math.max(IMAGE_FLOOR_BYTES, spent.image) + 4 * frame);
  }
  expect(historyCost.allocated).toBeLessThanOrEqual(
    baseCost.allocated * 1.2 + 8 * (IMAGE_FLOOR_BYTES + 4 * frame),
  );

  // The same deployment ten times further on: a replica that pulled it at the first rounds is
  // handed the newer image over what it holds.
  const later = new Deployment("doc");
  const writers = new Overwrites();
  await later.push(writers.rounds(8));
  await later.image();
  const path = temporaryPath("cold-rebase");
  const store = await openNativeStore(nativeModule().Store, path);
  await store.setup(schema);
  const first = await later.pull();
  pageWrite(store, first);
  await later.push(writers.rounds(72), 24);
  await later.image();
  const newer = await later.pull();
  expect(newer.checkpoint?.hash).not.toBe(first.checkpoint?.hash);
  pageWrite(store, newer);
  const rowId = await pulledId(TABLE, ROW);
  const expected = await later.value();
  expect(canonical(await store.merge.value.read({ table: TABLE, rowId, field: "doc" }))).toBe(
    expected,
  );
  await store.close();
  expect(canonical(await reopened(path, "doc"))).toBe(expected);
}, 1_200_000);

/**
 * A group whose author saw only an early group of another actor, pushed after that actor's later
 * groups were folded into the field's state image: its witness names a group the image does not
 * carry, so the pull carries that group's fact and context beside it, and a replica standing on
 * the image places it and reads what the deployment holds, again once reopened.
 */
test("a stale author's group pulls with what its witness names below the image", async () => {
  const [early, stale] = WRITERS as [Uint8Array, Uint8Array];
  const encoder = new TextEncoder();
  const write = (clock: Clock, actor: Uint8Array, counter: bigint, key: string) => {
    const frame = new Frame(
      {
        groupId: groupId(actor, counter),
        authorContextRoot: unhex(clock.root),
        witness: clock.witness(hex(actor)),
      },
      [
        {
          type: "mapAssign" as const,
          address: null,
          key: encoder.encode(key),
          value: { kind: "string" as const, value: `${hex(actor)}:${counter}` },
        },
      ],
    );
    if (clock.advance(frame.group, frame.root, frame.witness) === undefined)
      throw new Error("the group did not place");
    return frame;
  };
  const writer = new Clock(new Uint8Array(32));
  const groups = Array.from({ length: 8 }, (_, counter) =>
    write(writer, early, BigInt(counter), "early"),
  );
  const behind = new Clock(new Uint8Array(32));
  const [first] = groups;
  if (first === undefined || behind.advance(first.group, first.root, first.witness) === undefined)
    throw new Error("the first group did not place");
  const late = write(behind, stale, 0n, "stale");
  const deployment = new Deployment("doc");
  await deployment.push(groups.map((frame) => frame.bytes));
  await deployment.image();
  expect(await deployment.imaged()).toBe(true);
  await deployment.push([late.bytes], groups.length);
  const page = await deployment.pull();
  expect(page.effects.map((effect) => effect.learned !== undefined)).toEqual([true]);
  const path = temporaryPath("stale-author");
  const expected = await deployment.value();
  expect(canonical(await replica(path, page, "doc"))).toBe(expected);
  expect(canonical(await reopened(path, "doc"))).toBe(expected);
}, 600_000);
