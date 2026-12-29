/**
 * `node node_modules/.cache/oracle-build/reaped.mjs`: a keyring's reap pass (`component/reaper.ts`).
 *
 * Each pass is run to its end, every scheduled step a transaction of its own under Convex's limits
 * (docs/spec/sync/keys.yaml, Retained, Gone): reaped stagings that hold nothing, each a few index
 * ranges and one row; one staging's wraps past the bytes a transaction reads; a reaped root's rows;
 * and a pass over more dropped rows than one transaction schedules functions. A pass deletes exactly
 * what its rule names, and grows with what it walks.
 */
import { LIMITS } from "../../src/lib/limits";
import { reap } from "../../src/component/keyrings";
import type { Collection } from "../../src/component/pass";
import { Reaper } from "../../src/component/reaper";
import { type Ctx, Versions } from "./store";
import type { Gone, Retained } from "../../../../docs/spec/sync/keys.yaml";

const SMALL = 100;
/** {@link Retained}: a reaped staging for each index range a transaction reads. */
const HEADS = LIMITS.indexRanges;
/** Rows of these bytes, 2,048 of them past the bytes a transaction reads. */
const WIDE = 10_000;
/** Rows no transaction reads ten of, so a reap of 100 spans steps. */
const DEEP = 100_000;
/** No pass here takes as many steps: one that does repeats itself. */
const STEPS = 1000;

/** Index ranges begun and documents read; and the most one step walked, the documents it read and
 * the dead index entries it stepped past ({@link Versions.tombs}). */
type Spent = {
  readonly ranges: number;
  readonly read: number;
  readonly most: number;
  readonly dead: number;
};
type Ran = (Spent & { readonly steps: number }) | { readonly failed: string };
type State = "staged" | "reaped";
const FOLD = new ArrayBuffer(1);

const said = (error: unknown): string => (error instanceof Error ? error.message : String(error));
const hex = (at: number): string => at.toString(16).padStart(64, "0");

class Keyring {
  readonly store = new Versions();
  #scheduled: unknown[] = [];
  #most = 0;
  #dead = 0;

  constructor() {
    this.store.tombs = new Map();
  }

  async seed<T>(body: (ctx: Ctx) => Promise<T>): Promise<T> {
    this.store.unlimited = true;
    const out = await this.store.write(body);
    this.store.unlimited = false;
    return out;
  }

  static async root(this: void, ctx: Ctx, row: string, reaped = false): Promise<string> {
    return String(
      await ctx.db.insert("keyrings", {
        root: `root ${row}`,
        table: "spaces",
        row,
        head: "head",
        length: 0,
        generations: 0,
        removals: 0,
        status: reaped ? { kind: "reaped" } : { kind: "keyed", key: "newest" },
      }),
    );
  }

  static async staging(
    this: void,
    ctx: Ctx,
    keyring: string,
    at: number,
    state: State,
  ): Promise<string> {
    const key = `generation ${hex(at)}`;
    await ctx.db.insert("stagings", {
      keyring,
      key,
      device: hex(at),
      account: "account",
      state,
      fold: FOLD,
    });
    return key;
  }

  static async wrap(
    this: void,
    ctx: Ctx,
    keyring: string,
    key: string,
    at: number,
    bytes = 1,
  ): Promise<void> {
    await ctx.db.insert("wraps", {
      keyring,
      key,
      kind: "account",
      member: hex(at),
      recipient: new ArrayBuffer(32),
      bytes: new ArrayBuffer(bytes),
    });
  }

  static async entry(this: void, ctx: Ctx, keyring: string, at: number, bytes = 1): Promise<void> {
    await ctx.db.insert("entries", {
      keyring,
      at,
      bytes: new ArrayBuffer(bytes),
      generations: 0,
      removals: 0,
    });
  }

  /** `body` in a transaction whose scheduled calls are counted as Convex counts them. */
  async #step<T>(body: (ctx: Ctx) => Promise<T>): Promise<T> {
    const { read, dead } = this.store.counted;
    try {
      return await this.#stepped(body);
    } finally {
      const stepped = this.store.counted.dead - dead;
      this.#most = Math.max(this.#most, this.store.counted.read - read + stepped);
      this.#dead = Math.max(this.#dead, stepped);
    }
  }

  async #stepped<T>(body: (ctx: Ctx) => Promise<T>): Promise<T> {
    return await this.store.write(async (ctx) => {
      const scheduled: unknown[] = [];
      const scheduler = {
        runAfter: async (_: number, __: unknown, args: unknown) => {
          ctx.used.functionsScheduled += 1;
          if (ctx.used.functionsScheduled > LIMITS.functionsScheduled)
            throw new Error("Too many functions scheduled");
          scheduled.push(args);
          return await Promise.resolve("job");
        },
      };
      const out = await body(Object.assign(ctx, { scheduler }));
      this.#scheduled = scheduled;
      return out;
    });
  }

  async #counted(body: () => Promise<number>): Promise<Ran> {
    const before = { ...this.store.counted };
    this.#most = 0;
    this.#dead = 0;
    try {
      const steps = await body();
      const { ranges, read } = this.store.counted;
      return {
        ranges: ranges - before.ranges,
        read: read - before.read,
        most: this.#most,
        dead: this.#dead,
        steps,
      };
    } catch (error) {
      return { failed: said(error) };
    }
  }

  /** {@link Retained}: the pass over `keyring`, each step it schedules run in turn. */
  /** `keyring`'s reap to its end, `between` run after each step but the last. */
  async reap(keyring: string, between?: (step: number) => Promise<void>): Promise<Ran> {
    const handler: unknown = Reflect.get(reap, "_handler");
    if (typeof handler !== "function") return { failed: "no reap handler" };
    return await this.#counted(async () => {
      let args: unknown = { keyring };
      for (let step = 1; step <= STEPS; step++) {
        await this.#step(async (ctx) => {
          await Reflect.apply(handler, undefined, [ctx, args]);
        });
        if (this.#scheduled.length === 0) return step;
        [args] = this.#scheduled;
        await between?.(step);
      }
      throw new Error(`the pass did not end in ${STEPS} steps`);
    });
  }

  /** {@link Gone}: the pass over the dropped rows `work` names, and the reaps it started. */
  async gone(work: Collection): Promise<Ran> {
    return await this.#counted(async () => {
      let left = work;
      for (let step = 1; step <= STEPS; step++) {
        left = await this.#step(async (ctx) => {
          const reaper: Reaper = Reflect.construct(Reaper, [ctx]);
          return await reaper.pass(left);
        });
        if (left.gone === left.rows.length) return step;
      }
      throw new Error(`the pass did not end in ${STEPS} steps`);
    });
  }

  /** How many stagings stand in each state. */
  get states(): Record<string, number> {
    const out: Record<string, number> = {};
    for (const { state } of this.store.docs("stagings"))
      out[String(state)] = (out[String(state)] ?? 0) + 1;
    return out;
  }
}

const judged = (ran: Ran, wrong: string | undefined): Ran =>
  "failed" in ran || wrong === undefined ? ran : { failed: wrong };

/** `heads` reaped stagings, which hold nothing, beside one a page still files. */
const reaped = async (heads: number): Promise<Ran> => {
  const held = new Keyring();
  const keyring = await held.seed(async (ctx) => {
    const id = await Keyring.root(ctx, "row");
    for (let at = 0; at < heads; at++) await Keyring.staging(ctx, id, at, "reaped");
    await Keyring.staging(ctx, id, heads, "staged");
    return id;
  });
  const ran = await held.reap(keyring);
  const { states } = held;
  return judged(
    ran,
    states["reaped"] === undefined && states["staged"] === 1
      ? undefined
      : `${JSON.stringify(states)} left`,
  );
};

/** One reaped staging of `wraps` wide wraps, beside the live generation's one. */
const wide = async (wraps: number, bytes = WIDE): Promise<Ran> => {
  const held = new Keyring();
  const keyring = await held.seed(async (ctx) => {
    const id = await Keyring.root(ctx, "row");
    const staged = await Keyring.staging(ctx, id, 0, "reaped");
    await Keyring.wrap(ctx, id, "newest", 0);
    for (let at = 0; at < wraps; at++) await Keyring.wrap(ctx, id, staged, at, bytes);
    return id;
  });
  const ran = await held.reap(keyring);
  const left = held.store.count("wraps");
  return judged(
    ran,
    left === 1 ? undefined : `${left} wraps left, not the newest generation's one`,
  );
};

/** A reap that stopped inside one reaped staging's `wraps` wraps, which another reap then
 * finishes, while a second reaped staging with a wrap arrives past it: the resumed reap deletes the
 * second's wrap with it, never applying the first's cursor to it. */
const elsewhere = async (wraps: number): Promise<Ran> => {
  const held = new Keyring();
  const keyring = await held.seed(async (ctx) => {
    const id = await Keyring.root(ctx, "row");
    const staged = await Keyring.staging(ctx, id, 0, "reaped");
    for (let at = 0; at < wraps; at++) await Keyring.wrap(ctx, id, staged, at, DEEP);
    return id;
  });
  const ran = await held.reap(keyring, async (step) => {
    if (step !== 1) return;
    await held.seed(async (ctx) => {
      for (const doc of held.store.docs("wraps")) await ctx.db.delete(String(doc._id));
      for (const doc of held.store.docs("stagings")) await ctx.db.delete(String(doc._id));
      const key = await Keyring.staging(ctx, keyring, 1, "reaped");
      await Keyring.wrap(ctx, keyring, key, 0);
    });
  });
  const left = ["stagings", "wraps"].map((table) => held.store.count(table));
  return judged(ran, left.join() === "0,0" ? undefined : `${left.join()} stagings, wraps left`);
};

/** A reaped root's `rows` entries, standings, nodes, falls, tenures, seats, wraps, sender records,
 * stagings and invites, beside a keyring that stands. */
const dropped = async (rows: number, bytes = WIDE): Promise<Ran> => {
  const held = new Keyring();
  const keyring = await held.seed(async (ctx) => {
    const other = await Keyring.root(ctx, "other");
    await Keyring.entry(ctx, other, 0);
    const id = await Keyring.root(ctx, "row", true);
    await ctx.db.insert("accounts", { user: "u", root: "root row", keyring: id });
    for (let at = 0; at < rows; at++) {
      await Keyring.entry(ctx, id, at, bytes);
      await Keyring.staging(ctx, id, at, "reaped");
      await Keyring.wrap(ctx, id, "newest", at);
      await ctx.db.insert("standings", { keyring: id, member: hex(at), fold: FOLD });
      await ctx.db.insert("nodes", {
        keyring: id,
        at,
        account: hex(at),
        device: hex(at),
        rests: 0,
        fold: FOLD,
      });
      await ctx.db.insert("falls", { keyring: id, account: hex(at), place: at, fold: FOLD });
      await ctx.db.insert("tenures", { account: "root row", device: hex(at), from: 0 });
      await ctx.db.insert("seats", { keyring: id, member: hex(at), joined: true, role: "device" });
      await ctx.db.insert("senders", {
        keyring: id,
        key: "newest",
        sender: hex(at),
        bytes: new ArrayBuffer(1),
      });
      await ctx.db.insert("invites", {
        keyring: id,
        invite: hex(at),
        key: "key",
        token: hex(at),
        state: "open",
        fold: FOLD,
      });
      await ctx.db.insert("filings", {
        user: hex(at),
        handle: "handle",
        table: "spaces",
        row: "row",
        seated: true,
        at: 0,
      });
    }
    return id;
  });
  const ran = await held.reap(keyring);
  const left = [
    "keyrings",
    "entries",
    "accounts",
    "stagings",
    "standings",
    "nodes",
    "falls",
    "tenures",
    "seats",
    "wraps",
    "senders",
    "invites",
    "filings",
  ].map((table) => held.store.count(table));
  return judged(
    ran,
    left.join() === "1,1,0,0,0,0,0,0,0,0,0,0,0" ? undefined : `${left.join()} rows left`,
  );
};

/** `rows` dropped rows, each a keyring's. */
const gone = async (rows: number): Promise<Ran> => {
  const held = new Keyring();
  const row = (at: number): string => `spaces:${at}`;
  await held.seed(async (ctx) => {
    for (let at = 0; at < rows; at++) await Keyring.root(ctx, row(at));
  });
  const ran = await held.gone({
    pass: "collect",
    rows: Array.from({ length: rows }, (_, at) => ({
      table: "spaces",
      rowId: row(at),
      fields: [],
    })),
  });
  const stand = held.store
    .docs("keyrings")
    .filter(({ status }) => Reflect.get(Object(status), "kind") !== "reaped").length;
  return judged(ran, stand === 0 ? undefined : `${stand} keyrings of dropped rows not reaped`);
};

/** Each case at a size and tenfold it, what of it a count is judged against, and whether its pass
 * spans steps at both sizes, so one step's walk is judged too. */
const CASES = [
  ["reaped stagings", reaped, SMALL, (n: number) => n, false],
  ["wide wraps", wide, SMALL, (n: number) => n, false],
  ["reaped root", dropped, SMALL, (n: number) => n, false],
  ["dropped rows", gone, SMALL, (n: number) => n, false],
  ["deep wraps", (n: number) => wide(n, DEEP), SMALL, (n: number) => n, true],
  ["deep reaped root", (n: number) => dropped(n, DEEP), SMALL, (n: number) => n, true],
  ["resumed elsewhere", elsewhere, SMALL, (n: number) => n, true],
] as const;
const PAST = [
  ["reaped stagings", reaped, HEADS],
  ["wide wraps", wide, HEADS],
  ["dropped rows", gone, LIMITS.functionsScheduled + 1],
] as const;

const rows: { of: string; n: number; small: Ran; big: Ran; growth: number; stepped: number }[] = [];
/** A case that throws, its seed included, fails as itself and leaves the others to run. */
const tried = (run: (n: number) => Promise<Ran>, n: number): Promise<Ran> =>
  run(n).catch((error: unknown) => ({ failed: said(error) }));
for (const [of, run, n, units, spans] of CASES) {
  const small = await tried(run, n);
  const big = await tried(run, 10 * n);
  const growth =
    "failed" in small || "failed" in big
      ? Number.POSITIVE_INFINITY
      : Math.max(big.ranges / small.ranges, big.read / small.read) / (units(10 * n) / units(n));
  // docs/spec/sync/keys.yaml, Retained: a step resumes where the last stopped, so the dead index
  // entries one steps past are its own, whatever the pass's size; what it reads is its budget's.
  const stepped = !spans
    ? 1
    : "failed" in small || "failed" in big
      ? Number.POSITIVE_INFINITY
      : big.dead / Math.max(small.dead, 1);
  rows.push({ of, n, small, big, growth, stepped });
}
const past: { of: string; n: number; ran: Ran }[] = [];
for (const [of, run, n] of PAST) past.push({ of, n, ran: await tried(run, n) });

const worst = Math.max(...rows.map(({ growth, stepped }) => Math.max(growth, stepped)));
const pass = worst <= 2 && past.every(({ ran }) => !("failed" in ran));
process.stdout.write(
  `gate ${JSON.stringify({
    item: "P7",
    gate: "reaped: every step of a keyring's reap fits Convex's limits and resumes where the last stopped, past each limit",
    unit: "index ranges or documents read a row walked, or dead index entries one step stepped past, at 1,000 over 100",
    n: SMALL,
    m: 10 * SMALL,
    // A failed case grows without bound: JSON has no Infinity, so the count is spelled.
    at: Number.isFinite(worst) ? worst : String(worst),
    atM: 1,
    bound: "<= 2",
    pass,
    rows,
    past,
  })}\n`,
);
process.exitCode = pass ? 0 : 1;
