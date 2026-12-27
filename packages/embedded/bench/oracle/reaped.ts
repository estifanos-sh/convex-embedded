/**
 * `node node_modules/.cache/oracle-build/reaped.mjs`: a keyring's reap pass (`component/reaper.ts`)
 * and the `Remove`s that start it (`component/staged.ts`, `Staged.removed`).
 *
 * Each pass is run to its end, every scheduled step a transaction of its own under Convex's limits
 * (docs/spec/sync/keys.yaml, Retained, Gone): 4,096 live stagings, three of them with an earlier
 * run to delete, the first and the last included; tainted stagings that hold nothing, each a few
 * index ranges and one row; one staging's entries past the bytes a transaction reads; a reaped
 * root's rows; and a pass over more dropped rows than one transaction schedules functions. A pass
 * deletes exactly what its rule names, and grows with what it walks.
 *
 * A removal is counted beside `n` live stagings that wrap other members, one removal a staging,
 * and for a member `n` earlier generations filed: it touches the stagings wrapping its own member
 * alone (AGENTS.md, Principle 7).
 */
import { LIMITS } from "../../src/lib/limits";
import { writeWrap } from "../../src/lib/sealed";
import { Writer } from "../../src/lib/writer";
import { reap } from "../../src/component/keyrings";
import { Named } from "../../src/component/named";
import type { Collection } from "../../src/component/pass";
import { Reaper } from "../../src/component/reaper";
import { Staged } from "../../src/component/staged";
import { Standings } from "../../src/component/standings";
import { type Ctx, Versions } from "./store";
import type { Gone, Retained } from "../../../../docs/spec/sync/keys.yaml";

const SMALL = 100;
/** {@link Retained}: a live staging for each index range a transaction reads. */
const HEADS = LIMITS.indexRanges;
/** Entries of these bytes, 2,048 of them past the bytes a transaction reads. */
const WIDE = 10_000;
/** Entries no transaction reads ten of, so a reap of 100 spans steps. */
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
type State = "live" | "tainted";

const said = (error: unknown): string => (error instanceof Error ? error.message : String(error));
const hex = (at: number): string => at.toString(16).padStart(64, "0");
const WRAP = Writer.encode((out) => {
  writeWrap(out, { suite: 2, enc: new Uint8Array(1), sealed: new Uint8Array(1) });
}).slice().buffer;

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
    run: number,
  ): Promise<string> {
    const key = `generation ${hex(at)}`;
    await ctx.db.insert("stagings", {
      keyring,
      key,
      device: hex(at),
      account: "account",
      staged: 0,
      state,
      run,
      base: "head",
      from: 0,
      count: 0,
      tip: "head",
    });
    return key;
  }

  /** `member` named by the root at `at`: its entry and its standing (docs/spec/sync/keys.yaml, Paged). */
  static async member(
    this: void,
    ctx: Ctx,
    keyring: string,
    at: number,
    member: string,
  ): Promise<void> {
    await Keyring.entry(ctx, keyring, at, { member });
    await ctx.db.insert("standings", { keyring, member, appended: { at, seat: "member" } });
  }

  static async entry(
    this: void,
    ctx: Ctx,
    keyring: string,
    at: number,
    fields: { staged?: string; run?: number; member?: string },
    bytes = 1,
  ): Promise<void> {
    await ctx.db.insert("entries", {
      keyring,
      at,
      bytes: new ArrayBuffer(bytes),
      generations: 0,
      removals: 0,
      ...fields,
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

  /** {@link Retained}: `members` removed, each in a transaction of its own. */
  async remove(keyring: string, members: readonly string[]): Promise<Ran> {
    return await this.#counted(async () => {
      for (const member of members)
        await this.#step(async (ctx) => {
          await (await Keyring.staged(ctx, keyring)).removed(member);
        });
      return members.length;
    });
  }

  static async staged(this: void, ctx: Ctx, keyring: string): Promise<Staged> {
    const head = await ctx.db.get(keyring);
    const named: Named = Reflect.construct(Named, [ctx, head, false]);
    return Reflect.construct(Staged, [ctx, head, named, Reflect.construct(Standings, [ctx])]);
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

/** `heads` live stagings at their second run, three with their first still held. */
const live = async (heads: number): Promise<Ran> => {
  const held = new Keyring();
  const late = new Set([0, Math.floor(heads / 2), heads - 1]);
  const keyring = await held.seed(async (ctx) => {
    const id = await Keyring.root(ctx, "row");
    for (let at = 0; at < heads; at++) {
      const staged = await Keyring.staging(ctx, id, at, "live", 2);
      if (!late.has(at)) continue;
      await Keyring.entry(ctx, id, 0, { staged, run: 1 });
      await Keyring.entry(ctx, id, 0, { staged, run: 2 });
    }
    return id;
  });
  const ran = await held.reap(keyring);
  const runs = held.store.docs("entries").map(({ run }) => run);
  return judged(
    ran,
    runs.length !== late.size || runs.some((run) => run !== 2)
      ? `runs ${runs.join()} left of ${late.size} live ones`
      : held.states["live"] !== heads
        ? "a live staging deleted"
        : undefined,
  );
};

/** `heads` tainted stagings, which hold nothing, beside one live. */
const tainted = async (heads: number): Promise<Ran> => {
  const held = new Keyring();
  const keyring = await held.seed(async (ctx) => {
    const id = await Keyring.root(ctx, "row");
    for (let at = 0; at < heads; at++) await Keyring.staging(ctx, id, at, "tainted", 0);
    await Keyring.staging(ctx, id, heads, "live", 0);
    return id;
  });
  const ran = await held.reap(keyring);
  const { states } = held;
  return judged(
    ran,
    states["tainted"] === undefined && states["live"] === 1
      ? undefined
      : `${JSON.stringify(states)} left`,
  );
};

/** One tainted staging of `entries` wide entries, beside the log's own. */
const wide = async (entries: number, bytes = WIDE): Promise<Ran> => {
  const held = new Keyring();
  const keyring = await held.seed(async (ctx) => {
    const id = await Keyring.root(ctx, "row");
    const staged = await Keyring.staging(ctx, id, 0, "tainted", 1);
    await Keyring.entry(ctx, id, 0, {});
    for (let at = 0; at < entries; at++)
      await Keyring.entry(ctx, id, at, { staged, run: 1 }, bytes);
    return id;
  });
  const ran = await held.reap(keyring);
  const left = held.store.count("entries");
  return judged(ran, left === 1 ? undefined : `${left} entries left, not the log's one`);
};

/** A live staging whose `entries` earlier runs, one entry each, span steps, so a step resumes
 * inside the runs below its own, which stays. */
const runs = async (entries: number): Promise<Ran> => {
  const held = new Keyring();
  const keyring = await held.seed(async (ctx) => {
    const id = await Keyring.root(ctx, "row");
    const staged = await Keyring.staging(ctx, id, 0, "live", entries + 1);
    for (let at = 0; at < entries; at++)
      await Keyring.entry(ctx, id, at, { staged, run: at + 1 }, DEEP);
    await Keyring.entry(ctx, id, entries, { staged, run: entries + 1 });
    return id;
  });
  const ran = await held.reap(keyring);
  const left = held.store.docs("entries").map(({ run }) => run);
  return judged(
    ran,
    left.length === 1 && left[0] === entries + 1 && held.states["live"] === 1
      ? undefined
      : `runs ${left.join()} left`,
  );
};

/** A reap that stopped inside one tainted staging's `entries` entries, which another reap then
 * finishes, while a second tainted staging with a wrap arrives past it: the resumed reap deletes the
 * second's wrap with it, never applying the first's cursor to it. */
const elsewhere = async (entries: number): Promise<Ran> => {
  const held = new Keyring();
  const keyring = await held.seed(async (ctx) => {
    const id = await Keyring.root(ctx, "row");
    const staged = await Keyring.staging(ctx, id, 0, "tainted", 1);
    for (let at = 0; at < entries; at++) await Keyring.entry(ctx, id, at, { staged, run: 1 }, DEEP);
    return id;
  });
  const ran = await held.reap(keyring, async (step) => {
    if (step !== 1) return;
    await held.seed(async (ctx) => {
      for (const doc of held.store.docs("entries")) await ctx.db.delete(String(doc._id));
      for (const doc of held.store.docs("stagings")) await ctx.db.delete(String(doc._id));
      const key = await Keyring.staging(ctx, keyring, 1, "tainted", 1);
      await ctx.db.insert("wraps", { keyring, generations: 0, ...wrap(key, hex(9)) });
      await Keyring.entry(ctx, keyring, 0, { staged: key, run: 2 });
    });
  });
  const left = ["stagings", "wraps", "entries"].map((table) => held.store.count(table));
  return judged(
    ran,
    left.join() === "0,0,0" ? undefined : `${left.join()} stagings, wraps, entries left`,
  );
};

/** A reaped root's `rows` entries, seats, sender records, stagings and invites, beside a
 * keyring that stands. */
const dropped = async (rows: number, bytes = WIDE): Promise<Ran> => {
  const held = new Keyring();
  const keyring = await held.seed(async (ctx) => {
    const other = await Keyring.root(ctx, "other");
    await Keyring.entry(ctx, other, 0, {});
    const id = await Keyring.root(ctx, "row", true);
    await ctx.db.insert("accounts", { user: "u", root: "root row", keyring: id });
    for (let at = 0; at < rows; at++) {
      await Keyring.entry(ctx, id, at, {}, bytes);
      await Keyring.staging(ctx, id, at, "tainted", 0);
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
        at,
        key: "key",
        token: hex(at),
        state: "void",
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
    "seats",
    "senders",
    "invites",
    "filings",
  ].map((table) => held.store.count(table));
  return judged(ran, left.join() === "1,1,0,0,0,0,0,0" ? undefined : `${left.join()} rows left`);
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

const wrap = (key: string, member: string, filed?: true) => ({
  key,
  kind: "account" as const,
  member,
  recipient: new ArrayBuffer(32),
  bytes: WRAP,
  ...(filed === undefined ? {} : { filed }),
});

/** `count` members, each wrapped by one live staging of its own, removed one by one. */
const beside = async (count: number): Promise<Ran> => {
  const held = new Keyring();
  const members = Array.from({ length: count }, (_, at) => hex(at));
  const keyring = await held.seed(async (ctx) => {
    const id = await Keyring.root(ctx, "row");
    for (const [at, member] of members.entries()) await Keyring.member(ctx, id, at, member);
    await Keyring.staging(ctx, id, count, "live", 0);
    return id;
  });
  for (const [at, member] of members.entries())
    await held.seed(async (ctx) => {
      const staged = await Keyring.staged(ctx, keyring);
      await staged.stage(
        `generation ${at}`,
        hex(at),
        "account",
        [wrap(`generation ${at}`, member)],
        [],
      );
    });
  const ran = await held.remove(keyring, members);
  const { states } = held;
  return judged(
    ran,
    states["tainted"] === count && states["live"] === 1 ? undefined : JSON.stringify(states),
  );
};

/** One member `count` earlier generations filed, removed while one live staging wraps it. */
const refiled = async (count: number): Promise<Ran> => {
  const held = new Keyring();
  const member = hex(1);
  const device = hex(2);
  const keyring = await held.seed(async (ctx) => {
    const id = await Keyring.root(ctx, "row");
    await Keyring.member(ctx, id, 0, member);
    return id;
  });
  for (let at = 0; at <= count; at++)
    await held.seed(async (ctx) => {
      const key = `generation ${at}`;
      const staged = await Keyring.staged(ctx, keyring);
      await staged.stage(key, device, "account", [wrap(key, member, true)], []);
      if (at === count) return;
      const previous = at === 0 ? undefined : `generation ${at - 1}`;
      await staged.key(key, device, "account", [], 1, previous);
      await ctx.db.patch(keyring, { generations: at + 1 });
    });
  const ran = await held.remove(keyring, [member]);
  const { states } = held;
  return judged(
    ran,
    states["tainted"] === 1 && states["live"] === undefined ? undefined : JSON.stringify(states),
  );
};

/** Each case at a size and tenfold it, what of it a count is judged against, and whether its pass
 * spans steps at both sizes, so one step's walk is judged too. */
const CASES = [
  ["live heads", live, SMALL, (n: number) => n, false],
  ["tainted stagings", tainted, SMALL, (n: number) => n, false],
  ["wide entries", wide, SMALL, (n: number) => n, false],
  ["reaped root", dropped, SMALL, (n: number) => n, false],
  ["dropped rows", gone, SMALL, (n: number) => n, false],
  ["removals", beside, SMALL, (n: number) => n, false],
  ["refiled member", refiled, SMALL, () => 1, false],
  ["deep entries", (n: number) => wide(n, DEEP), SMALL, (n: number) => n, true],
  ["deep reaped root", (n: number) => dropped(n, DEEP), SMALL, (n: number) => n, true],
  ["deep live runs", runs, SMALL, (n: number) => n, true],
  ["resumed elsewhere", elsewhere, SMALL, (n: number) => n, true],
] as const;
const PAST = [
  ["live heads", live, HEADS],
  ["tainted stagings", tainted, HEADS],
  ["wide entries", wide, HEADS],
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
    gate: "reaped: every step of a keyring's reap fits Convex's limits and resumes where the last stopped, over 4,096 live stagings and past each limit, and a removal touches its own member's stagings alone",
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
