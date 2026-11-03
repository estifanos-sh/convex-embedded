import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { GenericId } from "convex/values";

import {
  CURRENT_WIRE_CONTRACT_ID,
  EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
} from "../src/contract/wire";
import { Lineage } from "../src/component/sequenced/lineage";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Refused, Retired } from "../../../docs/spec/fields/pins.yaml";

const seed = makeFunctionReference<"mutation">("notes:seed");
const edit = makeFunctionReference<"mutation">("notes:edit");
const text = makeFunctionReference<"query">("notes:text");
const push = makeFunctionReference<"mutation">("embedded:push");
const pull = makeFunctionReference<"query">("embedded:pull");
const page = makeFunctionReference<"mutation">("embedded:page");
const stats = makeFunctionReference<"query">("sequencer:stats");
const disclose = makeFunctionReference<"query">("sequencer:disclose");

/** Characters each rewrite holds at least: past `copyRebase`'s span bytes, as `drain-text`'s. */
const BULK = 4096;
/** Whole-text rewrites that move a field's oldest kept base past the seq they start from. */
const REWRITES = 3;

interface Stats {
  seq: number;
  floor: number;
  pin: number | null;
}
type Answer = null | { code: string; refusal: string };

/**
 * The `pins` product check: {@link Refused} on the notes' plain text, against
 * the private backend `run.ts --venue backend` deployed the bench's application to.
 *
 * 1. `refused`: a replica's first pin carrying a capability the deployment never minted is
 *    answered with its refusal (`capabilityForeign`) and pins nothing; the same pin under the
 *    capability a page discloses is answered taken, and while it stands, whole-text rewrites
 *    never move the field's floor past it. Released, the floor passes it.
 * 2. `cleared`: one device (on the addon, in this process) holds the note, goes offline (its pin
 *    holds the floor through rewrites), clears its store and comes back: the replica it retired
 *    sends no push again, and its removal releases its pins, so rewrites move the floor past
 *    where it pinned.
 *
 * 3. `retired`: {@link Retired}: a replica holding a pin is removed (`embedded:page` `remove`, as
 *    its device sends for a retired replica), which releases the pin; a first pin it then pushes
 *    under a disclosed capability is answered none taken and holds nothing.
 *
 * The device's own side of a refused pin (it holds none, and pins again once a page discloses
 * the field under another capability) needs a capability the deployment refuses for a page it
 * read, which no device can be handed: that side is read, not run. Every wait is bounded by
 * `EMBEDDED_CHECKS_SETTLE_MS` and the run by `EMBEDDED_BENCH_GUARD_MS`. It writes
 * `PREFIX.backend.SCALE.pins.json` and exits 1 when red.
 */
export class PinsCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "start";
    const verdict = new Verdict(out, scale, "pins");
    const guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${stage}`),
      guardMs,
    );
    const hosted = new ConvexHttpClient(url);
    const failures: string[] = [];
    const started = performance.now();
    const wait = async (what: string, done: () => Promise<boolean>): Promise<boolean> => {
      const deadline = performance.now() + settleMs;
      while (performance.now() < deadline) {
        if (await done()) return true;
        await new Promise((resolve) => setTimeout(resolve, 200));
      }
      failures.push(`${what} within ${settleMs} ms`);
      return false;
    };
    const run = crypto.randomUUID().slice(0, 8);
    stage = "seed";
    const [id] = (await hosted.mutation(seed, { run, count: 1 })) as GenericId<"notes">[];
    if (id === undefined) throw new Error("pins: the seed made no note");
    const field = Lineage.ref("notes", id, "plain");
    const read = async () => (await hosted.query(stats, { field })) as Stats | null;
    let fill = 0;
    /** One whole-text rewrite, once the deployment shows it. */
    const rewrite = async () => {
      const before = Array.from(((await hosted.query(text, { id, plain: true })) as string) ?? "");
      const next = String.fromCodePoint(0x61 + (fill++ % 26)).repeat(
        Math.max(BULK, before.length + 1),
      );
      await hosted.mutation(edit, { id, pos: 0, remove: before.length, text: next, plain: true });
      await wait(
        "a rewrite to land",
        async () => ((await hosted.query(text, { id, plain: true })) as string | null) === next,
      );
    };
    const rewrites = async () => {
      for (let at = 0; at < REWRITES; at += 1) await rewrite();
    };
    await rewrite();
    await wait("the note's field to start", async () => (await read()) !== null);

    stage = "refused";
    const replicaId = Array.from(crypto.getRandomValues(new Uint8Array(16)), (byte) =>
      byte.toString(16).padStart(2, "0"),
    ).join("");
    // A push names the epoch of the deployment's embedded state it replicates, as identity answers it.
    const { epoch, identityKey } = (await hosted.query(pull, {
      request: { kind: "identity", contractIds: [CURRENT_WIRE_CONTRACT_ID] },
    })) as { epoch: { id: string } | null; identityKey?: string };
    const pin = async (pins: unknown[]): Promise<Answer[]> =>
      (
        (await hosted.mutation(push, {
          request: {
            kind: "batch",
            deployment: url,
            epoch: epoch?.id ?? null,
            replicaId,
            replicaRoot: replicaId,
            partition: identityKey ?? EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
            runtime: { schemaHash: "", moduleGraphHash: "", contractId: CURRENT_WIRE_CONTRACT_ID },
            acked: -1,
            pending: [],
            pins,
            records: [],
          },
        })) as { pinned: Answer[] }
      ).pinned;
    const disclosed = (await hosted.query(disclose, { field })) as { seq: number; cap: string };
    const forged = await pin([
      { field, seq: disclosed.seq, capability: { seq: disclosed.seq, cap: "0".repeat(32) } },
    ]);
    if (forged.length !== 1 || forged[0]?.refusal !== "capabilityForeign")
      failures.push(`a forged first pin was answered ${JSON.stringify(forged)}`);
    if ((await read())?.pin !== null) failures.push("a refused first pin holds the field");
    const taken = await pin([{ field, seq: disclosed.seq, capability: disclosed }]);
    if (taken.length !== 1 || taken[0] !== null)
      failures.push(`a disclosed first pin was answered ${JSON.stringify(taken)}`);
    if ((await read())?.pin !== disclosed.seq)
      failures.push(`a taken pin at ${disclosed.seq} is not the field's lowest`);
    await rewrites();
    const held = await read();
    if (held === null || held.floor > disclosed.seq)
      failures.push(`the floor ${held?.floor} passed a live pin at ${disclosed.seq}`);
    const released = await pin([{ field }]);
    if (released.length !== 1 || released[0] !== null)
      failures.push(`a release was answered ${JSON.stringify(released)}`);
    await rewrites();
    await wait(
      `the floor to pass a released pin at ${disclosed.seq}`,
      async () => ((await read())?.floor ?? 0) > disclosed.seq,
    );

    stage = "retired";
    const live = (await hosted.query(disclose, { field })) as { seq: number; cap: string };
    const lasting = await pin([{ field, seq: live.seq, capability: live }]);
    if (lasting.length !== 1 || lasting[0] !== null)
      failures.push(`a first pin before the removal was answered ${JSON.stringify(lasting)}`);
    if ((await read())?.pin !== live.seq) failures.push("the replica to remove holds no pin");
    await hosted.mutation(page, {
      request: {
        kind: "remove",
        replicaId,
        era: 0,
        runtime: { schemaHash: "", moduleGraphHash: "", contractId: CURRENT_WIRE_CONTRACT_ID },
      },
    });
    await wait("a removed replica's pin to release", async () => (await read())?.pin === null);
    const late = (await hosted.query(disclose, { field })) as { seq: number; cap: string };
    const refused = await pin([{ field, seq: late.seq, capability: late }]);
    if (refused.length !== 0)
      failures.push(`a removed replica's late first pin was answered ${JSON.stringify(refused)}`);
    if ((await read())?.pin !== null) failures.push("a removed replica's late pin holds the field");

    stage = "cleared";
    const device = new Replica(join(stores, `pins-${run}`, "store.db"), url);
    // The device holds the field while a query it watches reads it: a dropped watch releases it,
    // so each watch stays open until its client closes.
    const holds = () =>
      new Promise<void>((resolve) => {
        device.watch<string | null>(text, { id, plain: true }, (answer) => {
          if (answer !== null) resolve();
        });
      });
    const settles = () =>
      Promise.race([
        device.idle().then(() => true),
        new Promise<boolean>((resolve) => setTimeout(() => resolve(false), settleMs)),
      ]);
    await device.open(true);
    await holds();
    let idle = await settles();
    await wait(
      "the device's first pin to land",
      async () => ((await read())?.pin ?? null) !== null,
    );
    const pinned = (await read())?.pin ?? null;
    await device.close();
    await device.open(false);
    await rewrites();
    const offline = await read();
    if (pinned !== null && (offline === null || offline.floor > pinned))
      failures.push(`the floor ${offline?.floor} passed an offline device's pin at ${pinned}`);
    await device.clear();
    await device.close();
    await device.open(true);
    await holds();
    idle &&= await settles();
    await rewrites();
    if (pinned !== null) {
      await wait(
        `the floor to pass a cleared replica's pin at ${pinned}`,
        async () => ((await read())?.floor ?? 0) > pinned,
      );
      if ((await read())?.pin === pinned)
        failures.push(`a cleared replica's pin at ${pinned} stays`);
    }
    await device.destroy();
    const ended = performance.now();

    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "pins",
      phase: "once",
      ops: 3 * REWRITES + 1,
      ms: ended - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      timed: [(performance.timeOrigin + started) / 1000, (performance.timeOrigin + ended) / 1000],
      check: {
        pass: failures.length === 0,
        failures,
        root: "not exposed by the product",
        lost: 0,
        intended: { heads: 0, rejected: 0 },
        happened: { heads: 0, rejected: 0 },
        cascade: { count: 0, records: 0, fraction: 0 },
        devices: [{ device: 0, idle, valuesMatch: true }],
      },
      stats: await read(),
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.pins.json`;
      await mkdir(dirname(path), { recursive: true });
      await writeFile(path, JSON.stringify(report, null, 2));
    }
    console.info(`check pins: ${JSON.stringify(report.check)}`);
    clearTimeout(guard);
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
