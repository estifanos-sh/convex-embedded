import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { Value } from "convex/values";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import { Lineage } from "../src/component/sequenced/lineage";
import type { Flipped, Reread } from "../../../docs/spec/fields/log.yaml";
import type { Barrier } from "../../../docs/spec/mutations/online.yaml";
import type { Lag } from "../../../docs/spec/fields/sequencer.yaml";
import type { Short } from "../../../docs/spec/queries/pagination.yaml";
import type { Ordered, Overlay } from "../../../docs/spec/queries/watches.yaml";

const seed = makeFunctionReference<"mutation">("kinds:seed");
const put = makeFunctionReference<"mutation">("kinds:put");
const get = makeFunctionReference<"query">("kinds:get");
const archive = makeFunctionReference<"query">("kinds:archive");
const derive = makeFunctionReference<"mutation">("kinds:derive");
const drop = makeFunctionReference<"mutation">("kinds:drop");
const kept = makeFunctionReference<"query">("kinds:row");
const listed = makeFunctionReference<"query">("kinds:listed");
const paged = makeFunctionReference<"query">("kinds:paged");
const nested = makeFunctionReference<"query">("kinds:nested");
const hold = makeFunctionReference<"mutation">("fieldlog:hold");
const release = makeFunctionReference<"mutation">("fieldlog:release");

type Kept = {
  _id: string;
  count: number;
  text: string;
  rich: { text: string };
  derived?: string;
  map: { a?: number; e?: number };
} | null;

const ROUNDS = 16;
const GROWN = 600_000;

/**
 * {@link Lag}, {@link Reread}, {@link Flipped}, {@link Barrier}, {@link Overlay}, {@link Short},
 * {@link Ordered}
 * (`bench/SPEC.md`). A round's rows
 * are `quiet` when the deployment's own subscription saw no change.
 */
export class LandedCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { scale, out, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "landed");
    let phase = "";
    const guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${phase}: ${failures.join("; ")}`),
      guardMs,
    );
    const at = <T>(name: string, ran: () => Promise<T>): Promise<T> => {
      phase = name;
      return ran();
    };
    const started = performance.now();
    const failures: string[] = [];
    const cancelled = await at("cancelled", () => this.rounds("cancelled", failures));
    const keyed = await at("keyed", () => this.rounds("keyed", failures));
    const flipped = await at("flipped", () => this.flipped(false, failures));
    const together = await at("together", () => this.flipped(true, failures));
    const sole = await at("sole", () => this.sole(failures));
    const forwarded = await at("forwarded", () => this.forwarded(failures));
    const unwatched = await at("unwatched", () => this.unwatched(failures));
    const left = await at("left", () => this.left("moved", failures));
    const gone = await at("gone", () => this.left("deleted", failures));
    const overlaid = await at("overlaid", () => this.overlaid(failures));
    const owned = await at("owned", () => this.owned(failures));
    const ordered = await at("ordered", () => this.ordered(failures));
    const ended = performance.now();
    clearTimeout(guard);
    console.log(
      `landed: cancelled ${cancelled} quiet of ${ROUNDS}, keyed ${keyed} quiet of ${ROUNDS}, flipped ${flipped} rejected, ${together} together, sole ${sole}, forwarded ${forwarded} of ${ROUNDS}, unwatched ${unwatched} of ${ROUNDS}, left ${left}, gone ${gone}, overlaid ${overlaid} of 3, owned ${owned}, ordered ${ordered} of 2, ${(ended - started).toFixed(0)} ms`,
    );
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "landed",
      phase: "once",
      ops: ROUNDS * 2,
      ms: ended - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      timed: [(performance.timeOrigin + started) / 1000, (performance.timeOrigin + ended) / 1000],
      counted: {
        cancelled,
        keyed,
        flipped,
        together,
        sole,
        forwarded,
        unwatched,
        left,
        gone,
        overlaid,
        owned,
        ordered,
        rounds: ROUNDS,
      },
      check: {
        pass: failures.length === 0,
        failures,
        root: "not exposed by the product",
        lost: 0,
        intended: { heads: 0, rejected: 0 },
        happened: { heads: 0, rejected: 0 },
        cascade: { count: 0, records: 0, fraction: 0 },
        devices: [{ device: 0, idle: true, valuesMatch: failures.length === 0 }],
      },
    };
    for (const failure of failures) console.error(`landed: ${failure}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.landed.json`;
      await mkdir(dirname(path), { recursive: true });
      await writeFile(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }

  static #text(this: void, row: unknown): string {
    return JSON.stringify(row, (_, held: unknown) =>
      typeof held === "object" && held !== null && !Array.isArray(held)
        ? Object.fromEntries(Object.entries(held).toSorted(([a], [b]) => a.localeCompare(b)))
        : held,
    );
  }

  #bounded<T>(waited: Promise<T>): Promise<T | undefined> {
    return Promise.race([
      waited,
      new Promise<undefined>((resolve) =>
        setTimeout(() => resolve(undefined), this.setting.settleMs),
      ),
    ]);
  }

  async #equal(
    name: string,
    run: string,
    hosted: ConvexHttpClient,
    devices: readonly Replica[],
    failures: string[],
  ): Promise<boolean> {
    let equal = true;
    for (const [device, replica] of devices.entries())
      if ((await this.#bounded(replica.idle().then(() => true))) === undefined) {
        failures.push(`${name}: device ${device} never went idle: ${await replica.stall()}`);
        equal = false;
      }
    const want = LandedCheck.#text(await hosted.query(get, { run }));
    for (const [device, replica] of devices.entries()) {
      const seen = await this.#bounded(
        replica.until<Kept>(get, { run }, (row) => LandedCheck.#text(row) === want),
      );
      if (seen === undefined) {
        const shown = LandedCheck.#text(await replica.query(get, { run })).slice(0, 300);
        failures.push(
          `${name}: device ${device} shows ${shown} where the deployment holds ${want.slice(0, 300)}`,
        );
        equal = false;
      }
    }
    return equal;
  }

  async #opened(
    run: string,
    name: string,
    hosted: ConvexHttpClient,
  ): Promise<{ paths: string[]; devices: Replica[]; id: string }> {
    const { url, stores } = this.setting;
    await hosted.mutation(seed, { run });
    const paths = [0, 1].map((device) =>
      join(stores, `landed-${name}-${run}-${device}`, "store.db"),
    );
    const devices = paths.map((path) => new Replica(path, url));
    let id = "";
    for (const replica of devices) {
      await replica.open(true);
      replica.watch(get, { run }, () => undefined);
      const row = await this.#bounded(replica.until<Kept>(get, { run }, (held) => held !== null));
      id = row?._id ?? id;
    }
    return { paths, devices, id };
  }

  /** A field's fold can be held only once a write started its log. */
  async #started(devices: readonly Replica[], id: string, run: string): Promise<void> {
    const [first] = devices;
    if (first === undefined) return;
    await first.mutation(put, { id, field: "text", value: "s" });
    for (const replica of devices) {
      await this.#bounded(replica.until<Kept[]>(listed, { run }, (rows) => rows[0]?.text === "s"));
      await this.#bounded(replica.idle());
    }
  }

  async rounds(kind: "cancelled" | "keyed", failures: string[]): Promise<number> {
    const { url } = this.setting;
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const { devices, id } = await this.#opened(run, kind, hosted);
    const [first, second] = devices;
    if (first === undefined || second === undefined) return 0;
    let moves = 0;
    const watcher = new ConvexClient(url);
    const unwatch = watcher.onUpdate(get, { run }, () => {
      moves += 1;
    });
    let quiet = 0;
    const write = (replica: Replica, args: Record<string, Value>): Promise<unknown> =>
      replica.mutation(put, { id, ...args });
    for (let round = 0; round < ROUNDS; round += 1) {
      const held = (await hosted.query(get, { run })) as Kept;
      const before = moves;
      if (kind === "cancelled") {
        const count = held?.count ?? 0;
        await Promise.all([
          write(first, { field: "count", value: count + 1 }),
          write(second, { field: "count", value: count - 1 }),
        ]);
      } else {
        const stands = held?.map.a ?? 0;
        await Promise.all(
          devices.map(async (replica, device) => {
            await write(replica, { field: "map", value: { a: stands + device + 1 } });
            await write(replica, { field: "map", value: { a: stands } });
          }),
        );
      }
      const equal = await this.#equal(`${kind} round ${round}`, run, hosted, devices, failures);
      if (moves === before) quiet += 1;
      if (!equal) break;
    }
    unwatch();
    await watcher.close();
    for (const replica of devices) await replica.destroy();
    return quiet;
  }

  async flipped(together: boolean, failures: string[]): Promise<number> {
    const { url } = this.setting;
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const { paths, devices, id } = await this.#opened(run, `flipped-${together}`, hosted);
    for (const replica of devices) await replica.close();
    const back = paths.map((path) => new Replica(path, url));
    for (const [device, replica] of back.entries()) {
      await replica.open(false);
      await replica.mutation(put, { id, field: "text", value: "ab".charAt(device).repeat(GROWN) });
      await replica.close();
    }
    const returned = paths.map((path) => new Replica(path, url));
    const arrive = async (replicas: readonly Replica[]): Promise<void> => {
      await Promise.all(replicas.map((replica) => replica.open(true)));
      for (const replica of replicas) replica.watch(get, { run }, () => undefined);
      await this.#equal("flipped", run, hosted, replicas, failures);
    };
    if (together) await arrive(returned);
    else for (const replica of returned) await arrive([replica]);
    await this.#equal("flipped", run, hosted, returned, failures);
    let rejected = 0;
    for (const replica of returned) {
      const kept = await replica.query(archive, { run });
      rejected += Array.isArray(kept) ? kept.length : 0;
    }
    if (rejected !== 1) failures.push(`flipped: ${rejected} rejected revisions where 1 is kept`);
    for (const replica of returned) await replica.destroy();
    return rejected;
  }

  /** Each field fits and the row does not; holding the text's fold leaves only it to refuse. */
  async sole(failures: string[]): Promise<number> {
    const { url } = this.setting;
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const { paths, devices, id } = await this.#opened(run, "sole", hosted);
    await this.#started(devices, id, run);
    const [textPath, richPath] = paths;
    if (textPath === undefined || richPath === undefined) return 0;
    for (const replica of devices) await replica.close();
    const offline = [new Replica(textPath, url), new Replica(richPath, url)];
    const [writer, other] = offline;
    if (writer === undefined || other === undefined) return 0;
    await writer.open(false);
    await writer.mutation(put, { id, field: "text", value: "a".repeat(GROWN) });
    await writer.close();
    await other.open(false);
    const rich = { text: "b".repeat(GROWN), marks: [] };
    await other.mutation(put, { id, field: "rich", value: rich });
    await other.close();
    const ref = Lineage.ref("kinds", id, "text");
    const job: unknown = await hosted.mutation(hold, { field: ref });
    const flipping = new Replica(textPath, url);
    await flipping.open(true);
    flipping.watch(get, { run }, () => undefined);
    await this.#bounded(flipping.reach(({ session }) => session.inflightMutations === 0));
    const growing = new Replica(richPath, url);
    await growing.open(true);
    growing.watch(get, { run }, () => undefined);
    const watcher = new ConvexClient(url);
    await this.#bounded(
      new Promise<void>((resolve) => {
        watcher.onUpdate(get, { run }, (row: Kept) => {
          if (row?.rich.text !== "") resolve();
        });
      }),
    );
    await watcher.close();
    await hosted.mutation(release, { job, table: "kinds", rowId: id, field: "text", ref });
    const returned = [flipping, growing];
    await this.#equal("sole", run, hosted, returned, failures);
    let rejected = 0;
    for (const replica of returned) {
      const kept = await replica.query(archive, { run });
      rejected += Array.isArray(kept) ? kept.length : 0;
    }
    const flips = flipping.unclaimed + growing.unclaimed;
    if (rejected !== 1) failures.push(`sole: ${rejected} rejected revisions where 1 is kept`);
    if (flips !== 1 || flipping.unclaimed !== 1)
      failures.push(`sole: the log flipped ${flipping.unclaimed} of the text, ${flips} in all`);
    for (const replica of returned) await replica.destroy();
    return flips;
  }

  async unwatched(failures: string[]): Promise<number> {
    const { url } = this.setting;
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const hidden = String(await hosted.mutation(seed, { run: `${run}-hidden` }));
    const { paths, devices, id } = await this.#opened(run, "unwatched", hosted);
    const [path] = paths;
    for (const replica of devices) await replica.close();
    if (path === undefined) return 0;
    const device = new Replica(path, url);
    await device.open(true);
    let carried = 0;
    for (let round = 0; round < ROUNDS; round += 1) {
      const value = `round ${round}`;
      for (const [name, ran] of [
        ["put", () => device.mutation(put, { id, field: "text", value })],
        ["derive", () => device.mutation(derive, { id, hidden })],
      ] as const) {
        if ((await this.#bounded(ran().then(() => true))) === true) continue;
        failures.push(
          `unwatched round ${round}: the ${name} never answered: ${JSON.stringify(device.state())}; ${await device.stall()}`,
        );
        await device.destroy();
        return carried;
      }
      const row = (await hosted.query(get, { run })) as Kept;
      if (row?.derived === value) carried += 1;
      else failures.push(`unwatched round ${round}: ran over ${row?.derived} after ${value}`);
    }
    await device.destroy();
    return carried;
  }

  async left(how: "moved" | "deleted", failures: string[]): Promise<number> {
    const { url, stores } = this.setting;
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const id = String(await hosted.mutation(seed, { run }));
    const path = join(stores, `landed-left-${how}-${run}`, "store.db");
    const holding = new Replica(path, url);
    await holding.open(true);
    const shown = (rows: unknown[]) => rows.length === 1;
    await this.#bounded(holding.hold<Kept>(kept, { id }, (held) => held !== null));
    await this.#bounded(holding.hold(listed, { run }, shown));
    await holding.close();
    const device = new Replica(path, url);
    await device.open(true);
    await this.#bounded(device.hold(listed, { run }, shown));
    const ref = Lineage.ref("kinds", id, "text");
    await this.#started([device], id, run);
    const job: unknown = await hosted.mutation(hold, { field: ref });
    await device.mutation(put, { id, field: "text", value: "left" });
    await this.#bounded(device.reach(({ session }) => session.inflightMutations === 0));
    const owed = await this.#bounded(
      device
        .replication((state) => state.status === "online" && state.sync === "queued")
        .then(() => true),
    );
    if (owed === undefined) failures.push(`left ${how}: the write was never owed`);
    if (how === "moved") {
      await hosted.mutation(put, { id, field: "run", value: `${run}-out` });
      const out = await this.#bounded(
        device.hold(listed, { run }, (rows: unknown[]) => rows.length === 0),
      );
      if (out === undefined)
        failures.push(
          `left ${how}: the device lists ${JSON.stringify(await device.query(listed, { run }))?.slice(0, 200)} where the deployment lists none`,
        );
    } else await hosted.mutation(drop, { id });
    const idle = await this.#bounded(device.idle().then(() => true));
    if (idle === undefined)
      failures.push(`left ${how}: the device never went idle: ${await device.stall()}`);
    await hosted.mutation(release, { job, table: "kinds", rowId: id, field: "text", ref });
    let landed = idle === true ? 1 : 0;
    if (how === "moved") {
      const row = await this.#bounded(
        device.hold<Kept>(kept, { id }, (held) => held?.text === "left"),
      );
      if (row === undefined) {
        const held = await device.query(kept, { id });
        failures.push(`left ${how}: the row reads ${JSON.stringify(held)?.slice(0, 200)}`);
        landed = 0;
      }
    }
    await device.destroy();
    return landed;
  }

  async overlaid(failures: string[]): Promise<number> {
    const { url, stores } = this.setting;
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const note = String(await hosted.mutation(seed, { run: `${run}-note` }));
    const first = String(await hosted.mutation(seed, { run }));
    await hosted.mutation(seed, { run });
    await hosted.mutation(seed, { run });
    const path = join(stores, `landed-overlaid-${run}`, "store.db");
    const device = new Replica(path, url);
    type Paged = { page: { _id: string }[]; isDone: boolean; note?: unknown; notes?: unknown[] };
    const args = { run, note, paginationOpts: { numItems: 2, cursor: null } };
    const whole = (at: Paged) => at.page.length === 2;
    await device.open(true);
    await this.#bounded(device.hold<Paged>(paged, args, whole));
    await this.#bounded(device.hold<Paged>(nested, args, whole));
    await device.close();
    const offline = new Replica(path, url);
    await offline.open(true);
    offline.network.cut();
    await offline.online(false);
    await this.#bounded(offline.replication((state) => state.status !== "online"));
    await offline.mutation(drop, { id: note });
    await offline.mutation(drop, { id: first });
    const answers = () => true;
    let right = 0;
    const shown = (at: Paged) => JSON.stringify(at).slice(0, 300);
    const listing = await offline.until<Paged>(paged, args, answers);
    if (listing.note === null) right += 1;
    else failures.push(`overlaid: the object's place reads ${shown(listing)}`);
    if (listing.page.length === 1 && !listing.isDone) right += 1;
    else failures.push(`overlaid: the page ends done=${listing.isDone}: ${shown(listing)}`);
    const inner = await offline.until<Paged>(nested, args, answers);
    if (inner.notes?.every((at) => JSON.stringify(at) === '{"note":null}') === true) right += 1;
    else failures.push(`overlaid: the list's place reads ${shown(inner)}`);
    await offline.destroy();
    return right;
  }

  async owned(failures: string[]): Promise<number> {
    const { url, stores } = this.setting;
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const early = String(await hosted.mutation(seed, { run: `${run}-early` }));
    const [first, second] = [
      String(await hosted.mutation(seed, { run })),
      String(await hosted.mutation(seed, { run })),
    ];
    await hosted.mutation(seed, { run });
    await hosted.mutation(seed, { run });
    const path = join(stores, `landed-owned-${run}`, "store.db");
    const device = new Replica(path, url);
    type Paged = { page: { _id: string }[]; isDone: boolean };
    const args = { run, note: early, paginationOpts: { numItems: 3, cursor: null } };
    await device.open(true);
    await this.#bounded(device.hold<Paged>(paged, args, (at) => at.page.length === 3));
    await device.close();
    const offline = new Replica(path, url);
    await offline.open(true);
    offline.network.cut();
    await offline.online(false);
    await this.#bounded(offline.replication((state) => state.status !== "online"));
    await offline.mutation(drop, { id: first });
    await offline.mutation(drop, { id: second });
    await offline.mutation(put, { id: early, field: "run", value: run });
    const listing = await offline.until<Paged>(paged, args, () => true);
    const shown = listing.page[0]?._id === early ? 1 : 0;
    if (shown === 0)
      failures.push(
        `owned: the page lists ${JSON.stringify(listing.page.map(({ _id }) => _id))}, done ${listing.isDone}, not ${early} first`,
      );
    await offline.destroy();
    return shown;
  }

  async ordered(failures: string[]): Promise<number> {
    const { url, stores } = this.setting;
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const id = String(await hosted.mutation(seed, { run }));
    const device = new Replica(join(stores, `landed-ordered-${run}`, "store.db"), url);
    await device.open(true);
    let watched: unknown;
    const stop = device.watch<Kept>(kept, { id }, (row) => {
      watched = row;
    });
    const written = (row: Kept) => row?.derived === "d" && row.map.e === 1 && row.map.a === 2;
    await this.#bounded(device.until<Kept>(kept, { id }, (row) => row !== null));
    await device.mutation(put, { id, field: "derived", value: "d" });
    await device.mutation(put, { id, field: "map", value: { e: 1, a: 2 } });
    await this.#bounded(device.idle());
    await this.#bounded(device.until<Kept>(kept, { id }, written));
    const live = new ConvexClient(url);
    const theirs = await this.#bounded(
      new Promise<unknown>((resolve) => {
        const unwatch = live.onUpdate(kept, { id }, (row: Kept) => {
          if (!written(row)) return;
          unwatch();
          resolve(row);
        });
      }),
    );
    await live.close();
    const want = LandedCheck.#keys(theirs);
    let ordered = 0;
    for (const [how, answer] of [
      ["a held watch", watched],
      ["a query call", await device.query(kept, { id })],
    ] as const) {
      const keys = LandedCheck.#keys(answer);
      if (keys === want) ordered += 1;
      else failures.push(`ordered: ${how} names ${keys}, the plain Convex client ${want}`);
    }
    stop();
    await device.destroy();
    return ordered;
  }

  static #keys(this: void, value: unknown): string {
    return JSON.stringify(value, (_, held: unknown) =>
      typeof held === "object" && held !== null ? held : 0,
    );
  }

  async forwarded(failures: string[]): Promise<number> {
    const { url } = this.setting;
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const hidden = String(await hosted.mutation(seed, { run: `${run}-hidden` }));
    const { devices, id } = await this.#opened(run, "forwarded", hosted);
    const [first] = devices;
    if (first === undefined) return 0;
    let carried = 0;
    for (let round = 0; round < ROUNDS; round += 1) {
      const value = `round ${round}`;
      await first.mutation(put, { id, field: "text", value });
      await first.mutation(derive, { id, hidden });
      const equal = await this.#equal(`forwarded round ${round}`, run, hosted, devices, failures);
      const row = (await hosted.query(get, { run })) as Kept;
      if (row?.derived === value) carried += 1;
      else failures.push(`forwarded round ${round}: ran over ${row?.derived} after ${value}`);
      if (!equal) break;
    }
    for (const replica of devices) await replica.destroy();
    return carried;
  }
}
