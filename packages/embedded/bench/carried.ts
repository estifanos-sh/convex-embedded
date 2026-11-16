import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import { convexToJson } from "convex/values";
import type { Page } from "playwright";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import type { Setting } from "./search";
import { BrowserReplica } from "./tabs/replica";
import { Verdict } from "./verdict";
import type { Stranded, Suspended } from "../../../docs/spec/runtime/tabs.yaml";
import type { Depart } from "../../../docs/spec/storage/opfs.md";

const window = makeFunctionReference<"query">("watch:window");

declare global {
  var owning: PromiseWithResolvers<void> | undefined;
  var granted: PromiseWithResolvers<void> | undefined;
  var written: { posted: Promise<unknown>[]; refused: string[]; answered: number } | undefined;
  var taking: Promise<string> | undefined;
}

const GATE = `{
  const locks = navigator.locks;
  if (locks) {
    const request = locks.request.bind(locks);
    locks.request = (name, options, work) =>
      request(name, options, async (lock) => {
        if (lock !== null && name.includes("storage-owner") && globalThis.owning) {
          globalThis.granted?.resolve();
          await globalThis.owning.promise;
        }
        return work(lock);
      });
  }
}`;

/**
 * Every lock a page holds or asks for, released at once on `dropLocks()` while the page lives, its
 * request rejected: what WebKit's `WebLockManager::suspend` does to a page entering the back-forward
 * cache (`clientIsGoingAway`).
 */
const SUSPENDING = `{
  const locks = navigator.locks;
  if (locks) {
    const request = locks.request.bind(locks);
    const asked = new Set();
    locks.request = (name, options, work) => {
      if (typeof options === "function") [options, work] = [{}, options];
      let drop;
      const dropped = new Promise((_, reject) => { drop = reject; });
      dropped.catch(() => undefined);
      const entry = { drop, gone: false };
      asked.add(entry);
      const granted = request(name, options, (lock) => {
        if (entry.gone) return undefined;
        return Promise.race([Promise.resolve(work(lock)), dropped.catch(() => undefined)]);
      }).finally(() => asked.delete(entry));
      return Promise.race([granted, dropped]);
    };
    globalThis.dropLocks = () => {
      for (const entry of asked) {
        entry.gone = true;
        entry.drop(new DOMException("The page was suspended.", "AbortError"));
      }
      asked.clear();
    };
  }
}`;

/** Every dedicated worker a page starts, kept where the page can end them. */
const WORKERS = `{
  const Started = Worker;
  globalThis.Worker = class extends Started {
    constructor(...args) {
      super(...args);
      (globalThis.started ??= []).push(this);
    }
  };
}`;

/** The carrying page's workers die at its `k`th removal of a staged frame, mid-carry. */
const KILLER = (k: number) => {
  const { prototype } = Storage;
  const remove = Reflect.get(prototype, "removeItem");
  let removed = 0;
  prototype.removeItem = function (this: Storage, key: string) {
    Reflect.apply(remove, this, [key]);
    if (!key.includes(":outbox:") && !key.includes(":stage:")) return;
    removed += 1;
    if (removed !== k) return;
    for (const worker of Object(globalThis).started ?? []) worker.terminate();
    Object.assign(globalThis, { killed: true });
  };
};

const HOLDER = `
const held = [];
const hold = async (directory) => {
  for await (const [, entry] of directory.entries()) {
    if (entry.kind === "directory") await hold(entry);
    else
      for (;;) {
        try {
          held.push(await entry.createSyncAccessHandle());
          break;
        } catch {
          await new Promise((resolve) => setTimeout(resolve, 1));
        }
      }
  }
};
onmessage = async ({ data }) => {
  if (data === "hold") await hold(await navigator.storage.getDirectory());
  else for (const handle of held) handle.close();
  postMessage(held.length);
};`;

interface Trial {
  readonly n: number;
  readonly held: boolean;
  readonly opening: string;
  readonly files: number;
  readonly refused: number;
  readonly refusal?: string;
  readonly unanswered: number;
  readonly lost: number;
  readonly twice: number;
}

interface Left {
  readonly n: number;
  readonly role: "leader" | "follower";
  readonly warm: boolean;
  readonly warned: boolean;
  readonly lost: number;
  readonly twice: number;
}

const LEFTS: readonly (readonly [number, Left["role"], boolean])[] = [
  [20, "follower", false],
  [20, "leader", false],
  [20, "follower", true],
  [200, "follower", true],
  [20, "leader", true],
  [200, "leader", true],
];

/** {@link Depart} {@link Suspended} {@link Stranded} */
export class CarriedCheck {
  constructor(
    private readonly setting: Setting,
    private readonly browser: string,
    private readonly built: string,
  ) {}

  private async trial(n: number): Promise<Trial> {
    const { url, stores, settleMs } = this.setting;
    const run = crypto.randomUUID().slice(0, 8);
    const device = new BrowserReplica(
      this.browser,
      join(stores, `carried-${run}`),
      this.built,
      url,
      2,
    );
    try {
      await device.before(GATE);
      await device.open(true);
      const [leader, follower] = device.pages;
      if (leader === undefined || follower === undefined)
        throw new Error("the device opened no follower");
      await follower.evaluate(() => {
        globalThis.owning = Promise.withResolvers();
        globalThis.granted = Promise.withResolvers();
        globalThis.written = { posted: [], refused: [], answered: 0 };
      });
      const half = Math.floor(n / 2);
      await this.post(follower, run, 0, half);
      await device.drop(leader);
      await follower.evaluate(() => globalThis.granted?.promise);
      await this.post(follower, run, half, n);
      const visitor = await device.visitor();
      const files = await visitor.evaluate(
        (source) =>
          new Promise<number>((resolve) => {
            const holder = new Worker(URL.createObjectURL(new Blob([source])));
            Object.assign(globalThis, { holder });
            holder.onmessage = ({ data }) => resolve(Number(data));
            holder.postMessage("hold");
          }),
        HOLDER,
      );
      const taken = await follower.evaluate(
        ([name, args]) => {
          globalThis.taking = tab.query(name, args).then(
            () => "answered",
            (error: unknown) => String(error),
          );
          globalThis.owning?.resolve();
          return globalThis.taking;
        },
        ["watch:window", JSON.stringify(convexToJson({ run, lo: 0, hi: 1 }))] as const,
      );
      await visitor.evaluate(
        () =>
          new Promise<void>((resolve) => {
            const { holder } = Object(globalThis);
            holder.onmessage = () => resolve();
            holder.postMessage("release");
          }),
      );
      await visitor.close();
      await follower.evaluate(() => {
        dispatchEvent(new Event("focus"));
      });
      const settled = follower.evaluate(() =>
        Promise.allSettled(globalThis.written?.posted ?? []).then(() => undefined),
      );
      await Promise.race([settled, new Promise((resolve) => setTimeout(resolve, settleMs))]);
      const { refused, answered } = await follower.evaluate(() => ({
        refused: globalThis.written?.refused ?? [],
        answered: globalThis.written?.answered ?? 0,
      }));
      await Promise.race([device.idle(), new Promise((resolve) => setTimeout(resolve, settleMs))]);
      const rows: unknown = await new ConvexHttpClient(url).query(window, { run, lo: 0, hi: n });
      const seen = Array.from({ length: n }, () => 0);
      for (const row of Array.isArray(rows) ? rows : []) {
        const { n: at } = Object(row);
        if (typeof at === "number") seen[at] = (seen[at] ?? 0) + 1;
      }
      return {
        n,
        held: taken?.includes("StoreHeld") === true,
        opening: taken?.slice(0, 200) ?? "",
        files,
        refused: refused.length,
        ...(refused[0] === undefined ? {} : { refusal: refused[0].slice(0, 200) }),
        unanswered: n - refused.length - answered,
        lost: seen.filter((count) => count === 0).length,
        twice: seen.reduce((sum, count) => sum + Math.max(0, count - 1), 0),
      };
    } finally {
      await device.destroy().catch(() => undefined);
    }
  }

  private async left(n: number, role: "leader" | "follower", warm: boolean): Promise<Left> {
    const { url, stores } = this.setting;
    const run = crypto.randomUUID().slice(0, 8);
    const device = new BrowserReplica(
      this.browser,
      join(stores, `left-${run}`),
      this.built,
      url,
      3,
    );
    try {
      await device.open(true);
      const [leader, follower, staying] = device.pages;
      if (leader === undefined || follower === undefined || staying === undefined)
        throw new Error("the device opened no follower");
      const ending = role === "leader" ? leader : follower;
      await ending.evaluate(() => {
        globalThis.written = { posted: [], refused: [], answered: 0 };
      });
      if (warm) {
        await this.post(ending, run, n, n + 1);
        await ending.evaluate(() =>
          Promise.allSettled(globalThis.written?.posted ?? []).then(() => undefined),
        );
      }
      const landing = this.landed(run, n);
      const warned = await this.post(ending, run, 0, n, true);
      await device.drop(ending);
      await landing;
      const rows: unknown = await new ConvexHttpClient(url).query(window, { run, lo: 0, hi: n });
      const seen = Array.from({ length: n }, () => 0);
      for (const row of Array.isArray(rows) ? rows : []) {
        const { n: at } = Object(row);
        if (typeof at === "number") seen[at] = (seen[at] ?? 0) + 1;
      }
      return {
        n,
        role,
        warm,
        warned,
        lost: seen.filter((count) => count === 0).length,
        twice: seen.reduce((sum, count) => sum + Math.max(0, count - 1), 0),
      };
    } finally {
      await device.destroy().catch(() => undefined);
    }
  }

  /** Resolves once the deployment holds every one of the run's `n` writes, or at the guard. */
  private landed(run: string, n: number): Promise<void> {
    const live = new ConvexClient(this.setting.url);
    return new Promise<void>((resolve) => {
      const guard = setTimeout(resolve, this.setting.settleMs);
      live.onUpdate(window, { run, lo: 0, hi: n }, (rows: unknown) => {
        const held = new Set<unknown>();
        for (const row of Array.isArray(rows) ? rows : []) held.add(Object(row).n);
        if (held.size < n) return;
        clearTimeout(guard);
        resolve();
      });
    }).finally(() => live.close());
  }

  /** A page hearing `beforeunload` suspends until an interaction, so only a `leaving` one hears it. */
  private async post(
    page: Page,
    run: string,
    from: number,
    to: number,
    leaving = false,
  ): Promise<boolean> {
    const args = [];
    for (let at = from; at < to; at += 1)
      args.push(JSON.stringify(convexToJson({ run, count: 1, bytes: 8, from: at })));
    return await page.evaluate(
      ([name, each, leaves]) => {
        for (const held of each) {
          const posted = tab.mutation(name, held).then(
            () => {
              if (globalThis.written) globalThis.written.answered += 1;
            },
            (error: unknown) => {
              globalThis.written?.refused.push(String(error));
            },
          );
          globalThis.written?.posted.push(posted);
        }
        if (!leaves) return false;
        const leaving = new Event("beforeunload", { cancelable: true });
        dispatchEvent(leaving);
        return leaving.defaultPrevented;
      },
      ["watch:seed", args, leaving] as const,
    );
  }

  private async spikeWait(run: string, n: number, ms: number): Promise<number> {
    const start = performance.now();
    const live = new ConvexClient(this.setting.url);
    await new Promise<void>((resolve) => {
      const guard = setTimeout(resolve, ms);
      live.onUpdate(window, { run, lo: 0, hi: n }, (rows: unknown) => {
        const held = new Set<unknown>();
        for (const row of Array.isArray(rows) ? rows : []) held.add(Object(row).n);
        if (held.size < n) return;
        clearTimeout(guard);
        resolve();
      });
    });
    await live.close();
    return Math.round(performance.now() - start);
  }

  /**
   * Waits for the device to carry every frame the stage holds and push what it ran, so a write
   * landing twice lands before the count: the frames the stage still holds at the guard.
   */
  private async spikeDrain(device: BrowserReplica): Promise<number> {
    if (device.pages.length === 0) return -1;
    let staged = await device.census();
    for (let at = 0; at < 40 && staged > 0; at += 1) {
      await new Promise((resolve) => setTimeout(resolve, 500));
      staged = await device.census();
    }
    await Promise.race([device.idle(), new Promise((resolve) => setTimeout(resolve, 20_000))]);
    await new Promise((resolve) => setTimeout(resolve, 1000));
    return staged;
  }

  private async spikeCount(run: string, n: number) {
    const rows: unknown = await new ConvexHttpClient(this.setting.url).query(window, {
      run,
      lo: 0,
      hi: n,
    });
    const seen = Array.from({ length: n }, () => 0);
    for (const row of Array.isArray(rows) ? rows : []) {
      const { n: at } = Object(row);
      if (typeof at === "number" && at < n) seen[at] = (seen[at] ?? 0) + 1;
    }
    return {
      landed: seen.filter((count) => count > 0).length,
      twice: seen.reduce((sum, count) => sum + Math.max(0, count - 1), 0),
    };
  }

  private async spikeRow(n: number, how: string, gap: number): Promise<unknown> {
    const { url, stores } = this.setting;
    const run = crypto.randomUUID().slice(0, 8);
    const tabs = ["handoff", "follower", "back", "midcarry"].includes(how) ? 2 : 1;
    const device = new BrowserReplica(
      this.browser,
      join(stores, `r-${run}`),
      this.built,
      url,
      tabs,
    );
    const each: string[] = [];
    for (let at = 0; at < n; at += 1)
      each.push(JSON.stringify(convexToJson({ run, count: 1, bytes: 8, from: at })));
    const started = performance.now();
    let heard = 0;
    try {
      if (how === "back") await device.before(SUSPENDING);
      if (how === "midcarry") await device.before(WORKERS);
      await Promise.race([
        device.open(true),
        new Promise((_, reject) => setTimeout(() => reject(new Error("open stalled")), 90_000)),
      ]);
      const page = ["follower", "back", "midcarry"].includes(how)
        ? device.pages[1]
        : device.pages[0];
      if (page === undefined) throw new Error("no page");
      await page.exposeFunction("spikeHeard", () => {
        heard += 1;
      });
      await Promise.race([
        page.evaluate(
          (one) => tab.mutation("watch:seed", one),
          JSON.stringify(convexToJson({ run, count: 1, bytes: 8, from: n })),
        ),
        new Promise((_, reject) =>
          setTimeout(() => reject(new Error("warm write stalled")), 60_000),
        ),
      ]);
      const closed = page.waitForEvent("close").catch(() => undefined);
      const crashed = page.waitForEvent("crash").catch(() => undefined);
      const loaded = page.waitForEvent("load").catch(() => undefined);
      if (how === "midcarry")
        await device.pages[0]?.evaluate(KILLER, Math.max(1, Math.floor(n / 10)));
      const burst = page.evaluate(
        ([name, held, mode, wait]) => {
          const write = (one: string) =>
            void tab.mutation(name, one).then(
              () => void Object(globalThis).spikeHeard(),
              () => undefined,
            );
          for (const one of held) write(one);
          if (mode === "late") setTimeout(() => globalThis.close(), wait);
          if (["same", "handoff", "follower", "midcarry", "rotate"].includes(mode))
            globalThis.close();
          if (mode === "back") {
            dispatchEvent(new PageTransitionEvent("pagehide", { persisted: true }));
            Object(globalThis).dropLocks();
          }
          if (mode === "nav") location.assign("/elsewhere");
          if (mode === "reload") location.reload();
        },
        ["watch:seed", each, how, gap] as const,
      );
      let beforeNext = -1;
      let reopen = true;
      let restored: boolean | undefined;
      if (how === "back") {
        await burst;
        await new Promise((resolve) => setTimeout(resolve, 3000));
        restored = await page.evaluate(() => {
          dispatchEvent(new PageTransitionEvent("pageshow", { persisted: true }));
          return true;
        });
        reopen = false;
      } else if (how === "midcarry" || how === "rotate") {
        void burst.catch(() => undefined);
        await Promise.race([closed, new Promise((resolve) => setTimeout(resolve, 3000))]);
        if (!page.isClosed()) throw new Error("window.close did not close");
        await device.drop(page).catch(() => undefined);
        if (how === "midcarry") {
          const carrier = device.pages[0];
          await carrier
            ?.waitForFunction(() => Object(globalThis).killed === true, undefined, {
              timeout: 20_000,
            })
            .catch(() => undefined);
          restored = await carrier?.evaluate(() => Object(globalThis).killed === true);
          if (carrier !== undefined) await device.drop(carrier).catch(() => undefined);
        } else {
          await new Promise((resolve) => setTimeout(resolve, 3000));
          console.error(`rotate: deleted ${JSON.stringify(await device.empty())}`);
        }
      } else if (how === "same" || how === "late" || how === "handoff" || how === "follower") {
        void burst.catch(() => undefined);
        await Promise.race([closed, new Promise((resolve) => setTimeout(resolve, 3000 + gap))]);
        if (!page.isClosed()) throw new Error("window.close did not close");
        await device.drop(page).catch(() => undefined);
        if (how === "handoff" || how === "follower") reopen = false;
      } else if (how === "pw") {
        await burst;
        await device.drop(page);
      } else if (how === "nav") {
        void burst.catch(() => undefined);
        await Promise.race([loaded, new Promise((resolve) => setTimeout(resolve, 10_000))]);
        await device.drop(page);
      } else if (how === "reload") {
        void burst.catch(() => undefined);
        await Promise.race([loaded, new Promise((resolve) => setTimeout(resolve, 10_000))]);
        await new Promise((resolve) => setTimeout(resolve, 3000));
        beforeNext = (await this.spikeCount(run, n)).landed;
        await page.evaluate((to) => tab.open(to), url);
        reopen = false;
      } else if (how === "crash") {
        await burst;
        await device.crash(page);
        await crashed;
        await device.drop(page).catch(() => undefined);
      } else if (how === "quit") {
        await burst;
        await device.quit();
      } else {
        await burst;
        await this.spikeWait(run, n, 60_000);
        await device.drop(page);
      }
      const heardAtClose = heard;
      let staged = -1;
      if (reopen) {
        await new Promise((resolve) => setTimeout(resolve, 3000));
        beforeNext = (await this.spikeCount(run, n)).landed;
        staged = await device.census();
        await device.follow();
      }
      const ms = await this.spikeWait(run, n, 15_000 + n * 50);
      const left = await this.spikeDrain(device);
      const { landed, twice } = await this.spikeCount(run, n);
      return {
        shape: process.env.SPIKE_SHAPE ?? "main",
        n,
        how,
        gap,
        lost: n - landed,
        landed,
        beforeNext,
        staged,
        heard: heardAtClose,
        twice,
        ms,
        left,
        ...(restored === undefined ? {} : { restored }),
        total: Math.round(performance.now() - started),
      };
    } catch (error) {
      return {
        shape: process.env.SPIKE_SHAPE ?? "main",
        n,
        how,
        gap,
        error: String(error).slice(0, 240),
      };
    } finally {
      await device.destroy().catch(() => undefined);
    }
  }

  private async spike(): Promise<void> {
    const rows = (process.env.SPIKE_ROWS ?? "").split(",").filter(Boolean);
    const rounds = Number(process.env.SPIKE_ROUNDS ?? 5);
    const sizes = (process.env.SPIKE_SIZES ?? "1,5,20,200").split(",").map(Number);
    const say = (row: unknown) => console.error(`spike ${JSON.stringify(row)}`);
    for (let round = 0; round < rounds; round += 1)
      for (const group of rows) {
        if (group === "loss")
          for (const n of sizes)
            for (const how of ["same", "pw"])
              say({ round, ...Object(await this.spikeRow(n, how, 0)) });
        else if (group === "late")
          for (const gap of (process.env.SPIKE_GAPS ?? "0,2,5,10,20,50,100,250,500")
            .split(",")
            .map(Number))
            say({ round, ...Object(await this.spikeRow(20, "late", gap)) });
        else if (group === "open") say({ round, ...Object(await this.spikeRow(200, "open", 0)) });
        else
          for (const n of (process.env.SPIKE_ENDS ?? "20,200").split(",").map(Number))
            say({ round, ...Object(await this.spikeRow(n, group, 0)) });
      }
  }

  async run(): Promise<void> {
    if (process.env.SPIKE_ROWS) {
      await this.spike();
      process.exit(0);
    }
    const { scale, out, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "carried", this.browser);
    const guard = setTimeout(
      () => verdict.fail("the carried check stalled past its guard"),
      guardMs,
    );
    const started = performance.now();
    const lefts: Left[] = [];
    for (const [n, role, warm] of LEFTS) {
      const left = await this.left(n, role, warm);
      console.error(`carried: left ${JSON.stringify(left)}`);
      lefts.push(left);
    }
    const trials = [await this.trial(20), await this.trial(200)];
    clearTimeout(guard);
    const failures: string[] = [];
    for (const left of lefts) {
      if (!left.warned) failures.push(`${left.role} page let ${left.n} writes go with no warning`);
      if (left.twice > 0)
        failures.push(`of ${left.n}: ${left.twice} writes of a closed ${left.role} applied twice`);
      if (!left.warm && left.role === "follower" && left.lost > 0)
        failures.push(
          `${left.role} page lost ${left.lost} of its ${left.n} first writes of a name`,
        );
    }
    for (const trial of trials) {
      console.error(`carried: ${JSON.stringify(trial)}`);
      const of = `of ${trial.n}`;
      if (!trial.held) failures.push(`${of}: the worker met no held file: ${trial.opening}`);
      if (trial.refused > 0)
        failures.push(`${of}: ${trial.refused} writes refused: ${trial.refusal ?? ""}`);
      if (trial.unanswered > 0) failures.push(`${of}: ${trial.unanswered} writes unanswered`);
      if (trial.lost > 0) failures.push(`${of}: ${trial.lost} writes lost`);
      if (trial.twice > 0) failures.push(`${of}: ${trial.twice} writes applied twice`);
    }
    for (const failure of failures) console.error(`carried: ${failure}`);
    const row: Row = {
      browser: this.browser,
      scale,
      subject: "embedded",
      workload: "carried",
      phase: "once",
      ops: trials.length,
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.carried.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(
        path,
        JSON.stringify(
          {
            browser: this.browser,
            rows: [row],
            scale,
            trials,
            lefts,
            check: { pass: failures.length === 0, failures },
          },
          null,
          2,
        ),
      );
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
