import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { record } from "../src/lib/record";
import type { SessionState } from "../src/peer/session";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import type { Tapped } from "./runner/tap";
import type { Setting } from "./search";
import { BrowserReplica } from "./tabs/replica";
import { Verdict } from "./verdict";
import type { Dialed, Members, Placed, Return } from "../../../docs/spec/sync/peers.yaml";
import type { Held } from "../../../docs/spec/sync/pages.yaml";

const create = makeFunctionReference<"mutation">("structured:create");
const rename = makeFunctionReference<"mutation">("structured:rename");
const snapshot = makeFunctionReference<"query">("structured:snapshot");
const held = makeFunctionReference<"query">("structured:held");

const ZERO: Tapped = {
  connections: 0,
  up: { bytes: 0, frames: 0, controls: 0 },
  down: { bytes: 0, frames: 0, controls: 0 },
};

function decodeTapped(value: unknown): Tapped {
  const tapped = record(record(value)?.relayed);
  const carried = (name: "up" | "down") => {
    const held = record(tapped?.[name]);
    const read = (field: string): number => {
      const count = held?.[field];
      return typeof count === "number" ? count : 0;
    };
    return { bytes: read("bytes"), frames: read("frames"), controls: read("controls") };
  };
  const connections = tapped?.connections;
  return {
    connections: typeof connections === "number" ? connections : 0,
    up: carried("up"),
    down: carried("down"),
  };
}

function less(after: Tapped, before: Tapped): Tapped {
  return {
    connections: after.connections - before.connections,
    up: {
      bytes: after.up.bytes - before.up.bytes,
      frames: after.up.frames - before.up.frames,
      controls: after.up.controls - before.up.controls,
    },
    down: {
      bytes: after.down.bytes - before.down.bytes,
      frames: after.down.frames - before.down.frames,
      controls: after.down.controls - before.down.controls,
    },
  };
}

/**
 * The `shared` product check on browser devices: two browsers of one signed-in name, each with a
 * session of its store open, write one sheet's plain name (`structured:rename`), each write the
 * name with one more mark ({@link Members}). A page has no UDP socket, so every link is dialed by
 * key through the relay the deployment's directory names ({@link Dialed}): `run.ts` stands up a
 * stock relay behind a counting hop and sets it as the deployment's `CONVEX_EMBEDDED_RELAYS`, and the frames
 * the hop carried are read from `run.ts` over its channel.
 *
 * Each device holds the sheet through a watch kept open for the whole run, as an app showing it
 * does: a query the app drops takes its rows off the device ({@link Held}), and B's offline
 * writes read the sheet from its own store.
 *
 * 1. `link`: both sessions open; timed until each reports a link.
 * 2. `peer`: device B's replication is told the network went down (its socket to the deployment
 *    let go, its relay socket untouched); A types `operations` keystrokes, each awaited until B's
 *    own run of `structured:snapshot` shows it: B can only hold it through A's frames, placed in
 *    B's store ({@link Placed}). Counted per keystroke: the relay's frames and bytes each way.
 * 3. `both`: B, still cut off, types `operations` keystrokes, each awaited at A as in `peer`; B's
 *    records wait for its own lane ({@link Return}).
 * 4. `land`: B's network comes back; once both are idle the deployment's name holds every
 *    keystroke of both, once, and each device's name is the deployment's: 0 writes lost.
 */
export class SharingCheck {
  constructor(
    private readonly setting: Setting,
    private readonly browser: { name: string; built: string },
  ) {}

  async run(): Promise<void> {
    const { url, scale, operations, out, stores, settleMs, guardMs } = this.setting;
    const host = this.browser.name;
    const verdict = new Verdict(out, scale, "shared", host);
    verdict.watch();
    let stage = "open";
    const guard = setTimeout(
      () => verdict.fail(`the shared check stalled past its guard at ${stage}`),
      guardMs,
    );
    const failures: string[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const name = `shared-${run}`;
    const hosted = new ConvexHttpClient(url);
    const at = join(stores, `shared-${run}`);
    const a = new BrowserReplica(host, join(at, "a"), this.browser.built, url, 1);
    const b = new BrowserReplica(host, join(at, "b"), this.browser.built, url, 1);
    const bounded = async <T>(what: string, wait: Promise<T>): Promise<T | undefined> => {
      let timer: ReturnType<typeof setTimeout> | undefined;
      const late = new Promise<undefined>((resolve) => {
        timer = setTimeout(() => resolve(undefined), settleMs);
      });
      const answer = await Promise.race([wait.then((value) => ({ value })), late]);
      clearTimeout(timer);
      if (answer === undefined) {
        failures.push(`${what}: no answer within ${settleMs} ms`);
        console.error(
          `shared: ${what}: no answer within ${settleMs} ms, a ${JSON.stringify(a.shared)}, b ${JSON.stringify(b.shared)}`,
        );
      }
      return answer?.value;
    };
    const relayed = (): Promise<Tapped> =>
      new Promise((resolve) => {
        if (process.send === undefined) {
          failures.push("the browser shared check needs run.ts's channel to the relay's tap");
          resolve(ZERO);
          return;
        }
        process.once("message", (answer: unknown) => resolve(decodeTapped(answer)));
        process.send({ relayed: true });
      });
    const linked = (state: SessionState): boolean => state.kind === "open" && state.links > 0;

    await a.open(true);
    await b.open(true);
    for (const [who, device] of [
      ["a", a],
      ["b", b],
    ] as const)
      if ((await bounded(`signin: ${who}`, device.signIn(name))) !== true) {
        failures.push(`${who} was not admitted`);
        console.error(`shared: ${who} was not admitted`);
      }
    await hosted.mutation(create, { run, name: "" });
    const named = (answer: unknown): unknown => record(answer)?.name;
    const whole = (answer: unknown): boolean => record(record(answer)?.sheet)?.name === "";
    const hold = (device: BrowserReplica): Promise<true> =>
      new Promise((resolve) => {
        device.watch(held, { run }, (answer) => {
          if (whole(answer)) resolve(true);
        });
      });
    await bounded("seed: a holds the sheet", hold(a));
    await bounded("seed: b holds the sheet", hold(b));

    stage = "link";
    console.error(`shared: ${host} ${stage}`);
    const beforeLink = await relayed();
    const linking = performance.now();
    await bounded("link: open", Promise.all([a.share(), b.share()]));
    const states = await bounded("link", Promise.all([a.sharing(linked), b.sharing(linked)]));
    const link = {
      ms: performance.now() - linking,
      states,
      relayed: less(await relayed(), beforeLink),
    };
    console.error(`shared: ${host} link ${JSON.stringify(link)}`);

    const keystrokes = async (
      from: BrowserReplica,
      to: BrowserReplica,
      expected: () => string,
    ): Promise<{ relayed: Tapped; seen: number; ms: number }> => {
      const before = await relayed();
      const began = performance.now();
      let seen = 0;
      for (let at = 0; at < operations; at++) {
        const want = expected();
        await from.mutation(rename, { run, name: want });
        const got = await bounded(
          `${stage}: keystroke ${at}`,
          to.until(snapshot, { run }, (shown) => named(shown) === want),
        );
        if (named(got) !== want) break;
        seen += 1;
      }
      const ms = (performance.now() - began) / Math.max(seen, 1);
      return { relayed: less(await relayed(), before), seen, ms };
    };

    stage = "peer";
    console.error(`shared: ${host} ${stage}`);
    await b.hint(false);
    let typedA = "";
    let typedB = "";
    const peer = await keystrokes(a, b, () => (typedA += "a"));
    if (peer.seen !== operations)
      failures.push(`peer: b showed ${peer.seen} of ${operations} of a's keystrokes`);

    stage = "both";
    console.error(`shared: ${host} ${stage}`);
    const both = await keystrokes(b, a, () => typedA + (typedB += "b"));
    if (both.seen !== operations)
      failures.push(`both: a showed ${both.seen} of ${operations} of b's keystrokes`);

    stage = "land";
    console.error(`shared: ${host} ${stage}`);
    await b.hint(true);
    const landing = performance.now();
    await bounded(`${stage}: a idle`, a.idle());
    await bounded(`${stage}: b idle`, b.idle());
    const landed = performance.now() - landing;
    const deployed = named(await hosted.query(snapshot, { run }));
    const heldA = named(await a.query(snapshot, { run }));
    const heldB = named(await b.query(snapshot, { run }));
    const count = (held: unknown, mark: string): number =>
      typeof held === "string" ? held.split("").filter((c) => c === mark).length : 0;
    const lost = typedA.length - count(deployed, "a") + (typedB.length - count(deployed, "b"));
    if (lost !== 0) failures.push(`land: the deployment holds ${JSON.stringify(deployed)}`);
    if (heldA !== deployed || heldB !== deployed)
      failures.push(
        `land: a holds ${JSON.stringify(heldA)}, b ${JSON.stringify(heldB)}, the deployment ${JSON.stringify(deployed)}`,
      );
    const land = { ms: landed };

    await a.unshare();
    await b.unshare();
    const closed = [a.shared.kind, b.shared.kind];
    if (closed.some((kind) => kind !== "closed")) failures.push(`close: ${closed.join(", ")}`);
    await a.destroy();
    await b.destroy();
    clearTimeout(guard);
    for (const failure of failures) console.error(`shared: ${failure}`);
    const perKeystroke = ({ up, down }: Tapped) => ({
      up: { frames: up.frames / operations, bytes: up.bytes / operations },
      down: { frames: down.frames / operations, bytes: down.bytes / operations },
    });
    const row: Row = {
      browser: host,
      scale,
      subject: "embedded",
      workload: "shared",
      phase: "once",
      ops: 2 * operations,
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: host,
      rows: [row],
      scale,
      operations,
      link,
      peer: { ...peer, perKeystroke: perKeystroke(peer.relayed) },
      both: { ...both, perKeystroke: perKeystroke(both.relayed) },
      land,
      deployed,
      lost,
      closed,
      check: { pass: failures.length === 0, failures, lost },
    };
    console.log(`shared: ${JSON.stringify(report)}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.shared.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
