import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test } from "vitest";

import { Arena } from "../../src/component/merge/arena";
import { Image, type Fact } from "../../src/component/merge/image";
import { Tree, type TreeRead } from "../../src/component/merge/tree";
import { Clock, ClockTrie } from "../../src/merge/clock";
import { Frame } from "../../src/merge/frame";
import { hex, unhex } from "../../src/merge/identity";
import type { AuthoredOperation } from "../../src/merge/operation";
import { delivery, settings } from "../testkit/merge/history";
import { type Placed, placement } from "../testkit/merge/placement";
import { nativeModule } from "../testkit/native";
import { groupId } from "../testkit/typist";

type Apply = (kind: string, epoch: string, frames: string[]) => string;
type Install = (kind: string, image: string, learned: string, frames: string[]) => string;
type Field = (
  kind: string,
  image: string,
  learned: string,
  frames: string[],
  history: string[],
) => string;

interface Installed {
  readonly observed: unknown;
  readonly verdicts: readonly string[];
  readonly image: {
    readonly bytes: number;
    readonly groups: number;
    readonly operations: number;
    readonly facts: number;
    readonly contexts: number;
    readonly nodes: number;
  };
}

const hooks = () => {
  const { testkitMergeApply: apply, testkitMergeInstall: install } = nativeModule() as unknown as {
    testkitMergeApply?: Apply;
    testkitMergeInstall?: Install;
  };
  if (apply === undefined || install === undefined) {
    throw new Error("build the native artifact with testkit");
  }
  return { apply, install };
};

/** One arena tree's pages in memory. */
class Pages {
  readonly #pages = new Map<string, ArrayBuffer>();

  readonly read: TreeRead = async (ranges) =>
    new Map(
      [...this.#pages].filter(([position]) =>
        ranges.some(([first, last]) => position >= first && position <= last),
      ),
    );

  write(written: ReadonlyMap<string, Uint8Array>, removed: readonly string[] = []) {
    for (const position of removed) this.#pages.delete(position);
    for (const [position, bytes] of written) this.#pages.set(position, bytes.slice().buffer);
  }
}

/** A field's arena folded in memory, and the groups it placed, by group id. */
class Folded {
  readonly #values = new Pages();
  readonly #order = new Pages();
  readonly placed = new Map<string, Placed>();
  root = Tree.empty;

  async fold(slice: readonly Placed[]): Promise<boolean> {
    const next = await Arena.values(
      this.root,
      slice,
      { values: this.#values.read, order: this.#order.read },
      this.placed.size,
    );
    if (next === undefined) return false;
    this.#values.write(next.update.written, next.update.removed);
    this.#order.write(next.order);
    this.root = next.update.root;
    for (const each of slice) this.placed.set(each.frame.group.id, each);
    return true;
  }

  /** The fact and context of the placed group `id`. */
  #fact(id: string): { fact: Fact; context: readonly [Uint8Array, ClockTrie] } {
    const placed = this.placed.get(id);
    if (placed === undefined) throw new Error(`no group ${id} was folded`);
    const { frame, height, context } = placed;
    const cut = unhex(frame.root);
    return {
      fact: { actor: frame.actor, counter: frame.counter, height, cut },
      context: [cut, context.trie()],
    };
  }

  /** Each actor's latest folded group. */
  get latest(): string[] {
    const latest = new Map<string, Placed>();
    for (const each of this.placed.values()) {
      const actor = hex(each.frame.actor);
      const held = latest.get(actor);
      if (held === undefined || held.frame.counter < each.frame.counter) latest.set(actor, each);
    }
    return [...latest.values()].map(({ frame }) => frame.group.id);
  }

  async image(): Promise<Uint8Array> {
    const latest = this.latest.map((id) => this.#fact(id));
    const first = [...this.placed.values()][0]?.frame;
    return await Image.encode({
      epoch: 0n,
      lineage: first?.lineage ?? new Uint8Array(32),
      root: this.root,
      read: this.#values.read,
      facts: latest.map(({ fact }) => fact),
      contexts: latest.map(({ context: [root, trie] }) => [root, trie.summary] as const),
      nodes: Folded.#nodes(latest.map(({ context }) => context[1])),
    });
  }

  static #nodes(tries: readonly ClockTrie[]): Uint8Array[] {
    const nodes = new Map<string, Uint8Array>();
    for (const trie of tries)
      for (const [key, body] of trie.fresh(() => false)) nodes.set(key, body);
    return [...nodes.values()];
  }

  /**
   * What the deployment ships beside `frames` for a device that installed this image: the fact
   * and context of each folded group their witnesses name.
   */
  learned(frames: readonly Frame[]): string {
    const named = new Set(frames.flatMap((frame) => frame.witness.named));
    const shipped = [...named].filter((id) => this.placed.has(id)).map((id) => this.#fact(id));
    return hex(
      Image.learned({
        facts: shipped.map(({ fact }) => fact),
        contexts: shipped.map(({ context: [root, trie] }) => [root, trie.summary] as const),
        nodes: Folded.#nodes(shipped.map(({ context }) => context[1])),
      }),
    );
  }
}

const parsed = (answer: string): Installed => JSON.parse(answer) as Installed;

/**
 * Any drawn history of any field kind, folded to a drawn cut: a device that installs the arena's
 * image of that cut, learns what the rest of the history's witnesses name, and is delivered every
 * frame in the drawn order holds what a device replaying the whole history does, with the same
 * verdict for every frame.
 */
test("a device installing the image at any fold cut agrees with replaying the whole history", async () => {
  const { apply, install } = hooks();
  let compared = 0;
  let installed = 0;
  await hegel.testAsync(async (tc) => {
    const { kind, frames: raw } = delivery(tc, true);
    const order = placement(raw.map((frame) => Frame.decode(frame)));
    const cut = tc.draw(gs.integers({ minValue: 0, maxValue: order.length }));
    const folded = new Folded();
    if (!(await folded.fold(order.slice(0, cut)))) return;
    const rest = raw.filter((frame) => !folded.placed.has(Frame.decode(frame).group.id));
    const replayed = JSON.parse(
      apply(
        kind,
        "0",
        raw.map((frame) => hex(frame)),
      ),
    );
    const answer = parsed(
      install(
        kind,
        hex(await folded.image()),
        folded.learned(rest.map((frame) => Frame.decode(frame))),
        raw.map((frame) => hex(frame)),
      ),
    );
    expect({ observed: answer.observed, verdicts: answer.verdicts }).toEqual(replayed);
    compared += 1;
    if (cut > 0) installed += 1;
  }, settings(300));
  expect(installed).toBeGreaterThan(0);
  console.info(JSON.stringify({ compared, installed }));
}, 1_200_000);

/**
 * Any drawn history of any field kind, folded to a drawn cut: a device field installed from the
 * image, taught what the rest of the history's witnesses name and admitted the rest, reads as a
 * device field that admitted the whole history; what it would store hydrates to the same value;
 * and a group it authors is admitted by the field that holds the whole history.
 */
test("a device field standing on an image reads, stores and authors as one holding the history", async () => {
  const { testkitFieldInstall: field } = nativeModule() as unknown as {
    testkitFieldInstall?: Field;
  };
  if (field === undefined) throw new Error("build the native artifact with testkit");
  let installed = 0;
  await hegel.testAsync(async (tc) => {
    const { kind, frames: raw } = delivery(tc, true);
    const order = placement(raw.map((frame) => Frame.decode(frame)));
    const cut = tc.draw(gs.integers({ minValue: 1, maxValue: Math.max(1, order.length) }));
    if (order.length === 0) return;
    const folded = new Folded();
    if (!(await folded.fold(order.slice(0, cut)))) return;
    const rest = raw.filter((frame) => !folded.placed.has(Frame.decode(frame).group.id));
    const answer = JSON.parse(
      field(
        kind,
        hex(await folded.image()),
        folded.learned(rest.map((frame) => Frame.decode(frame))),
        rest.map((frame) => hex(frame)),
        raw.map((frame) => hex(frame)),
      ),
    ) as { value: unknown; hydrated: unknown; replayed: unknown; authored: string };
    expect(answer.value).toEqual(answer.replayed);
    expect(answer.hydrated).toEqual(answer.value);
    expect(answer.authored).toBe("admitted");
    installed += 1;
  }, settings(200));
  expect(installed).toBeGreaterThan(0);
}, 1_200_000);

const encoder = new TextEncoder();
const WRITERS = [unhex("ab".repeat(16)), unhex("cd".repeat(16)), unhex("ef".repeat(16))];

/**
 * A doc field whose three writers each overwrite the same `keys` keys `rounds` times, each having
 * seen everything placed before: its state is one contribution per key whatever the history.
 */
async function overwritten(
  keys: number,
  rounds: number,
): Promise<Installed & { readonly stored: number }> {
  const clock = new Clock(0n, new Uint8Array(32));
  const folded = new Folded();
  const counters = WRITERS.map(() => 0n);
  const frames: Frame[] = [];
  for (let round = 0; round < rounds; round += 1) {
    for (const [writer, actor] of WRITERS.entries()) {
      const counter = counters[writer] ?? 0n;
      counters[writer] = counter + 1n;
      const operations: AuthoredOperation[] = Array.from({ length: keys }, (_, key) => ({
        type: "mapAssign",
        address: null,
        key: encoder.encode(`k${key}`),
        value: { kind: "string", value: `${round}:${writer}` },
      }));
      const frame = new Frame(
        {
          groupId: groupId(actor, counter),
          epoch: 0n,
          authorContextRoot: unhex(clock.root),
          witness: clock.witness(hex(actor)),
        },
        operations,
      );
      const placed = clock.advance(frame.group, frame.root, frame.witness);
      if (placed === undefined || "refused" in placed) throw new Error("the group did not place");
      if (!(await folded.fold([{ frame, ...placed }]))) throw new Error("the arena refused");
      frames.push(frame);
    }
  }
  const { apply, install } = hooks();
  const { testkitFieldInstall: field } = nativeModule() as unknown as {
    testkitFieldInstall: Field;
  };
  const image = hex(await folded.image());
  const history = frames.map((frame) => hex(frame.bytes));
  const answer = parsed(install("doc", image, folded.learned([]), []));
  const replayed = JSON.parse(apply("doc", "0", history));
  expect(answer.observed).toEqual(replayed.observed);
  const device = JSON.parse(field("doc", image, folded.learned([]), [], history)) as {
    value: unknown;
    replayed: unknown;
    stored: number;
  };
  expect(device.value).toEqual(device.replayed);
  return { ...answer, stored: device.stored };
}

/**
 * An image costs what its field holds and its writers, never its history: the same state behind
 * ten times the overwrites ships and installs the same groups, operations, contexts and nodes, and
 * a device standing on it stores what it shipped.
 * Counted at 1x and 10x of the history at a fixed state size.
 */
test("installing an image costs the state it holds, never the history behind it", async () => {
  const base = await overwritten(8, 4);
  const history = await overwritten(8, 40);
  console.info(
    JSON.stringify({
      base: { ...base.image, stored: base.stored },
      history: { ...history.image, stored: history.stored },
    }),
  );
  expect(history.image.operations).toBe(base.image.operations);
  expect(history.image.groups).toBe(base.image.groups);
  expect(history.image.facts).toBe(base.image.facts);
  expect(history.image.contexts).toBe(base.image.contexts);
  expect(history.image.nodes).toBe(base.image.nodes);
  expect(history.image.bytes).toBeLessThanOrEqual(base.image.bytes + 64);
  expect(history.stored).toBeLessThanOrEqual(base.stored + 64);
}, 600_000);

/**
 * A clock trie's stored form is one spelling: for any drawn leaves, the summary and branch bodies
 * the Rust engine writes when it exports a context are byte for byte the ones the deployment's
 * `ClockTrie` files, so a replica learns a context a device exported as it learns one the
 * deployment shipped.
 */
test("a clock trie's stored form is the same bytes in both engines", async () => {
  const { testkitClockStored: stored } = nativeModule() as unknown as {
    testkitClockStored?: (leaves: string[]) => string;
  };
  if (stored === undefined) throw new Error("build the native artifact with testkit");
  await hegel.testAsync(async (tc) => {
    const count = tc.draw(gs.integers({ minValue: 0, maxValue: 12 }));
    const leaves = new Map<string, { counter: bigint; height: bigint }>();
    for (let index = 0; index < count; index += 1) {
      const actor = hex(
        Uint8Array.from(
          tc.draw(
            gs.arrays(gs.integers({ minValue: 0, maxValue: 255 }), { minSize: 16, maxSize: 16 }),
          ),
        ),
      );
      leaves.set(actor, {
        counter: tc.draw(gs.bigIntegers({ minValue: 0n, maxValue: 2n ** 59n })),
        height: tc.draw(gs.bigIntegers({ minValue: 0n, maxValue: 2n ** 64n - 1n })),
      });
    }
    const trie = ClockTrie.of(
      [...leaves].map(([actor, { counter, height }]) => ({ actor: unhex(actor), counter, height })),
    );
    const rust = JSON.parse(
      stored([...leaves].map(([actor, { counter, height }]) => `${actor}:${counter}:${height}`)),
    ) as { summary: string; bodies: string[] };
    expect(rust.summary).toBe(hex(trie.summary));
    expect(rust.bodies).toEqual(
      [...trie.fresh(() => false)].map(([, body]) => hex(body)).toSorted(),
    );
  }, settings(300));
});

type Rebase = (stages: string) => string;

interface Rebased {
  readonly value: unknown;
  readonly replayed: unknown;
  readonly hydrated: unknown;
  readonly cost: { readonly allocated: number; readonly blocks: number };
}

const rebaseHook = (): Rebase => {
  const { testkitFieldRebase: rebase } = nativeModule() as unknown as {
    testkitFieldRebase?: Rebase;
  };
  if (rebase === undefined) throw new Error("build the native artifact with testkit");
  return rebase;
};

/** A field folded in memory to `cut` groups of `order`. */
async function folded(order: readonly Placed[], cut: number): Promise<Folded | undefined> {
  const field = new Folded();
  return (await field.fold(order.slice(0, cut))) ? field : undefined;
}

/**
 * Any drawn history of any field kind, and a device that installed the image of one fold cut and
 * holds the groups after it up to a drawn point: when a pull brings the image of a later cut, the
 * device stands on it, keeping every group it holds past that cut, and then reads, after the rest
 * arrives, as a device that admitted the whole history; what it would store hydrates to the same.
 */
test("a device holding groups rebases onto a later image and reads as its whole history", async () => {
  const rebase = rebaseHook();
  let rebased = 0;
  await hegel.testAsync(async (tc) => {
    const { kind, frames: raw } = delivery(tc, true);
    const order = placement(raw.map((frame) => Frame.decode(frame)));
    if (order.length === 0) return;
    const [first, second, held] = [0, 1, 2]
      .map(() => tc.draw(gs.integers({ minValue: 1, maxValue: order.length })))
      .toSorted((left, right) => left - right) as [number, number, number];
    const early = await folded(order, first);
    const late = await folded(order, second);
    if (early === undefined || late === undefined) return;
    const holds = order.slice(first, held).map(({ frame }) => frame);
    const rest = order.slice(Math.max(held, second)).map(({ frame }) => frame);
    const answer = JSON.parse(
      rebase(
        JSON.stringify({
          kind,
          first: hex(await early.image()),
          taught: early.learned(order.slice(first).map(({ frame }) => frame)),
          held: holds.map((frame) => hex(frame.bytes)),
          second: hex(await late.image()),
          restTaught: late.learned(rest),
          rest: rest.map((frame) => hex(frame.bytes)),
          history: raw.map((frame) => hex(frame)),
        }),
      ),
    ) as Rebased;
    expect(answer.value).toEqual(answer.replayed);
    expect(answer.hydrated).toEqual(answer.value);
    if (held > second) rebased += 1;
  }, settings(200));
  expect(rebased).toBeGreaterThan(0);
}, 1_200_000);

/** Three writers each overwriting the same `keys` keys `rounds` times, as one group a round each. */
function overwrites(keys: number, rounds: number): Frame[] {
  const clock = new Clock(0n, new Uint8Array(32));
  const counters = WRITERS.map(() => 0n);
  const frames: Frame[] = [];
  for (let round = 0; round < rounds; round += 1) {
    for (const [writer, actor] of WRITERS.entries()) {
      const counter = counters[writer] ?? 0n;
      counters[writer] = counter + 1n;
      const frame = new Frame(
        {
          groupId: groupId(actor, counter),
          epoch: 0n,
          authorContextRoot: unhex(clock.root),
          witness: clock.witness(hex(actor)),
        },
        Array.from({ length: keys }, (_, key) => ({
          type: "mapAssign" as const,
          address: null,
          key: encoder.encode(`k${key}`),
          value: { kind: "string" as const, value: `${round}:${writer}` },
        })),
      );
      if (clock.advance(frame.group, frame.root, frame.witness) === undefined)
        throw new Error("the group did not place");
      frames.push(frame);
    }
  }
  return frames;
}

/**
 * A rebase costs the image it stands on and the groups held past its cut, never the history the
 * device holds: a device standing on the image of the first round and holding every group since,
 * rebased onto the image of all but the last round, allocates the same with ten times the rounds
 * between. Counted at 1x and 10x of the history at a fixed state and a fixed three groups past the
 * cut.
 */
test("a rebase costs the image and the groups past its cut, never the history held", async () => {
  const rebase = rebaseHook();
  const cost = async (rounds: number) => {
    const frames = overwrites(8, rounds);
    const order = placement(frames);
    const early = await folded(order, 3);
    const late = await folded(order, order.length - 3);
    if (early === undefined || late === undefined) throw new Error("the arena refused");
    const answer = JSON.parse(
      rebase(
        JSON.stringify({
          kind: "doc",
          first: hex(await early.image()),
          taught: early.learned(frames.slice(3)),
          held: frames.slice(3).map((frame) => hex(frame.bytes)),
          second: hex(await late.image()),
          restTaught: late.learned([]),
          rest: [],
          history: frames.map((frame) => hex(frame.bytes)),
        }),
      ),
    ) as Rebased;
    expect(answer.value).toEqual(answer.replayed);
    return answer.cost;
  };
  const base = await cost(8);
  const history = await cost(80);
  console.info(JSON.stringify({ base, history }));
  expect(history.allocated).toBeLessThanOrEqual(base.allocated * 1.2 + 4096);
  expect(history.blocks).toBeLessThanOrEqual(base.blocks * 1.2 + 64);
}, 600_000);
