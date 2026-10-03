import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test } from "vitest";

import { Arena } from "../../src/component/merge/arena";
import { Image, type Fact } from "../testkit/merge/image";
import { Tree, type TreeRead } from "../../src/component/merge/tree";
import { Clock, type ClockTrie } from "../../src/merge/clock";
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
      contexts: latest.map(({ context }) => context),
    });
  }

  /**
   * What the deployment ships beside `frames` for a device that installed this image: the fact
   * and context of each folded group their witnesses name.
   */
  learned(frames: readonly Frame[]): string {
    const named = new Set(frames.flatMap((frame) => frame.witness.named));
    const shipped = [...named].filter((id) => this.placed.has(id)).map((id) => this.#fact(id));
    const nodes = new Map<string, Uint8Array>();
    for (const { context } of shipped) {
      for (const [key, body] of context[1].fresh(() => false)) nodes.set(key, body);
    }
    return JSON.stringify({
      facts: shipped.map(({ fact }) => ({
        actor: hex(fact.actor),
        counter: `${fact.counter}`,
        height: `${fact.height}`,
        cut: fact.cut === undefined ? null : hex(fact.cut),
      })),
      contexts: shipped.map(({ context: [root, trie] }) => [hex(root), hex(trie.summary)]),
      nodes: [...nodes.values()].map((body) => hex(body)),
    });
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
