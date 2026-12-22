/**
 * `node node_modules/.cache/oracle-build/signers.mjs`: one uncached signer lookup
 * (`component/signers.ts`, `Signers.find`) over a log of `n` `Remove`s before its anchor, an
 * account's log and an audience's, at `n` of 100 and 1,000 and one past Convex's 32,000
 * documents a query reads. A frame's era counts the log's `Remove`s before its anchor (Ranked), so
 * a lookup that reads them one by one grows with the log and fails past Convex's read limit; it
 * reads what the anchor names, the same count at every length (AGENTS.md, Principle 7). A
 * position a staged run joined to the log is read beside `n` stagings of other generations there
 * the reaper has not yet deleted (docs/spec/sync/keys.yaml, Staged, Retained), by a signer lookup
 * and by a member's page of the log: each reads the joined run's row alone, within the same index
 * ranges and documents at every `n`.
 */
import { Hasher, Hex } from "../../src/lib/digest";
import { Domain } from "../../src/lib/domain";
import { LIMITS } from "../../src/lib/limits";
import { type Entry, type Member, type Op, writeEntry } from "../../src/lib/sealed";
import { Writer } from "../../src/lib/writer";
import { Keyrings } from "../../src/component/keyring";
import { Signers } from "../../src/component/signers";
import { type Ctx, Versions } from "./store";
import type { Ranked } from "../../../../docs/spec/sync/peers.yaml";

const SMALL = 100;
const PAST = LIMITS.documentsRead + 1;
const DEVICE: Member = { kind: "device", key: new Uint8Array(32).fill(1) };
const ACCOUNT: Member = { kind: "account", key: new Uint8Array(32).fill(2) };
const ROOM = "spaces:signers";

/** {@link Ranked}: what one lookup read over a log of `removals`, or the failure it met. */
type Looked = { readonly read: number; readonly ranges: number } | { readonly failed: string };

/** {@link Ranked} */
class Log {
  readonly #bytes: Uint8Array[] = [];
  #prev: Uint8Array = new Uint8Array(32);

  append(op: Op): Uint8Array {
    const entry: Entry = {
      body: { suite: 1, prev: this.#prev, signer: DEVICE.key, op },
      signature: new Uint8Array(64),
    };
    const bytes = Writer.encode((out) => writeEntry(out, entry));
    this.#prev = new Hasher(Domain.SEAL_ENTRY).fixed(bytes).finish();
    this.#bytes.push(bytes);
    return bytes;
  }

  get entries(): readonly Uint8Array[] {
    return this.#bytes;
  }

  get tip(): string {
    return Hex.encode(this.#prev);
  }
}

/** The anchor a lookup names, the tip of its log there, and the era's `Remove`s it states. */
type Anchored = { readonly anchor: number; readonly tip: string; readonly removals: number };

/** {@link Ranked} */
class Lookup {
  /** An account's log: its device's `Root`, then `removals` `Remove`s. */
  static async account(this: void, removals: number): Promise<Looked> {
    const store = new Versions();
    store.unlimited = true;
    const log = new Log();
    log.append({ op: "root", name: { kind: "account", user: "u" }, member: DEVICE });
    for (let at = 0; at < removals; at++) log.append({ op: "remove", member: DEVICE });
    const room = Hex.encode(ACCOUNT.key);
    await store.write(async (ctx) => {
      await Lookup.#seed(ctx, { root: room, user: "u" }, log, () => ({}));
    });
    return await Lookup.#find(store, room, Lookup.#whole(log));
  }

  /** An audience's log: its account's `Root`, then `removals` `Remove`s, its account's log
   * seating the device. */
  static async audience(this: void, removals: number): Promise<Looked> {
    const store = new Versions();
    store.unlimited = true;
    const account = new Log();
    account.append({ op: "root", name: { kind: "account", user: "u" }, member: DEVICE });
    const log = new Log();
    log.append({
      op: "root",
      name: { kind: "row", table: "spaces", row: ROOM, keyed: true },
      member: ACCOUNT,
    });
    for (let at = 0; at < removals; at++) log.append({ op: "remove", member: DEVICE });
    await store.write(async (ctx) => {
      await Lookup.#seed(ctx, { root: Hex.encode(ACCOUNT.key), user: "u" }, account, () => ({}));
      await Lookup.#seed(ctx, { root: "audience", table: "spaces", row: ROOM }, log, (at) =>
        at === 0 ? {} : { member: Hex.encode(DEVICE.key), removed: true },
      );
    });
    return await Lookup.#find(store, ROOM, Lookup.#whole(log));
  }

  /** An audience's log whose one `Remove` a staged run joined to the log with its `Key`, beside
   * `competitors` stagings of other generations at its position the reaper has not yet deleted
   * (docs/spec/sync/keys.yaml, Staged, Retained), a lookup anchored past that `Remove`. */
  static async staged(this: void, competitors: number): Promise<Looked> {
    const competed = await Lookup.#competed(competitors);
    return "failed" in competed
      ? competed
      : await Lookup.#find(competed.store, ROOM, competed.anchored);
  }

  /** {@link Lookup.staged}'s log, paged whole by a member of its audience
   * (docs/spec/sync/keys.yaml, Appended): the page holds each of its positions' rows once, the
   * joined run's at its `Remove`. */
  static async paged(this: void, competitors: number): Promise<Looked> {
    const competed = await Lookup.#competed(competitors);
    if ("failed" in competed) return competed;
    const { store } = competed;
    const before = { ...store.counted };
    return await store.read(store.now, async (ctx) => {
      try {
        const keyrings: Keyrings = Reflect.construct(Keyrings, [ctx]);
        const { entries } = await keyrings.entries("u", "audience", 0, 3, undefined);
        const ats = entries.map(({ at }) => at).join(",");
        if (ats !== "0,1,2") return { failed: `a page at ${ats}, not 0,1,2` };
        return {
          read: store.counted.read - before.read,
          ranges: store.counted.ranges - before.ranges,
        };
      } catch (error) {
        return { failed: error instanceof Error ? error.message : String(error) };
      }
    });
  }

  static async #competed(
    this: void,
    competitors: number,
  ): Promise<{ store: Versions; anchored: Anchored } | { failed: string }> {
    const store = new Versions();
    store.unlimited = true;
    const account = new Log();
    account.append({ op: "root", name: { kind: "account", user: "u" }, member: DEVICE });
    const log = new Log();
    log.append({
      op: "root",
      name: { kind: "row", table: "spaces", row: ROOM, keyed: true },
      member: ACCOUNT,
    });
    log.append({ op: "remove", member: DEVICE });
    const anchored = { anchor: 2, tip: log.tip, removals: 1 };
    const generation = new Uint8Array(32).fill(3);
    log.append({
      op: "key",
      id: generation,
      recipient: { suite: 1, key: new Uint8Array(32) },
      members: new Uint8Array(0),
    });
    const [root, remove, key] = log.entries;
    if (root === undefined || remove === undefined || key === undefined)
      return { failed: "no log" };
    const member = Hex.encode(DEVICE.key);
    const staged = Hex.encode(generation);
    await store.write(async (ctx) => {
      const seated = await Lookup.#seed(
        ctx,
        { root: Hex.encode(ACCOUNT.key), user: "u" },
        account,
        () => ({}),
      );
      await ctx.db.insert("accounts", {
        user: "u",
        root: Hex.encode(ACCOUNT.key),
        keyring: seated,
      });
      const keyring = await ctx.db.insert("keyrings", {
        root: "audience",
        table: "spaces",
        row: ROOM,
        head: log.tip,
        length: 3,
        generations: 1,
        removals: 1,
        status: { kind: "keyed", key: staged },
      });
      const row = { keyring, generations: 0, member, removed: true as const };
      await ctx.db.insert("entries", {
        keyring,
        at: 0,
        bytes: root.slice().buffer,
        generations: 0,
        removals: 0,
        member: Hex.encode(ACCOUNT.key),
      });
      for (let at = 0; at < competitors; at++)
        await ctx.db.insert("entries", {
          ...row,
          at: 1,
          bytes: remove.slice().buffer,
          removals: 1,
          staged: `competitor ${at}`,
          run: 1,
        });
      await ctx.db.insert("entries", {
        ...row,
        at: 1,
        bytes: remove.slice().buffer,
        removals: 1,
        staged,
        run: 1,
      });
      await ctx.db.insert("entries", {
        keyring,
        at: 2,
        bytes: key.slice().buffer,
        generations: 1,
        removals: 1,
        key: staged,
        run: 1,
        after: { staged, run: 1 },
      });
    });
    return { store, anchored };
  }

  static #whole(this: void, log: Log): Anchored {
    return { anchor: log.entries.length, tip: log.tip, removals: log.entries.length - 1 };
  }

  static async #seed(
    this: void,
    ctx: Ctx,
    named: { root: string; user?: string; table?: string; row?: string },
    log: Log,
    fields: (at: number) => { member?: string; removed?: true },
  ): Promise<string> {
    const keyring = await ctx.db.insert("keyrings", {
      ...named,
      head: log.tip,
      length: log.entries.length,
      generations: 0,
      removals: log.entries.length - 1,
      status: { kind: "keyless" },
    });
    for (const [at, bytes] of log.entries.entries())
      await ctx.db.insert("entries", {
        keyring,
        at,
        bytes: bytes.slice().buffer,
        generations: 0,
        removals: at,
        ...fields(at),
      });
    return keyring;
  }

  static async #find(
    this: void,
    store: Versions,
    room: string,
    { anchor, tip, removals }: Anchored,
  ): Promise<Looked> {
    const before = { ...store.counted };
    return await store.read(store.now, async (ctx) => {
      try {
        const signers: Signers = Reflect.construct(Signers, [ctx]);
        const found = await signers.find({
          room,
          anchor,
          log: tip,
          account: 1,
          device: 1,
        });
        if (found === undefined) return { failed: "no signer found" };
        if (found.era.removals !== removals)
          return { failed: `era ${found.era.removals} removals, not ${removals}` };
        return {
          read: store.counted.read - before.read,
          ranges: store.counted.ranges - before.ranges,
        };
      } catch (error) {
        return { failed: error instanceof Error ? error.message : String(error) };
      }
    });
  }
}

const rows: { log: string; small: Looked; big: Looked; past: Looked }[] = [];
for (const [log, look] of [
  ["account", Lookup.account],
  ["audience", Lookup.audience],
  ["staged", Lookup.staged],
  ["paged", Lookup.paged],
] as const)
  rows.push({ log, small: await look(SMALL), big: await look(10 * SMALL), past: await look(PAST) });
const growth = (row: (typeof rows)[number]): number =>
  "read" in row.small && "read" in row.big
    ? Math.max(row.big.read / row.small.read, row.big.ranges / row.small.ranges)
    : Infinity;
const worst = Math.max(...rows.map(growth));
const pass =
  worst <= 2 &&
  rows.every(
    ({ past }) =>
      "read" in past && past.read <= LIMITS.documentsRead && past.ranges <= LIMITS.indexRanges,
  );
process.stdout.write(
  `${JSON.stringify({
    item: "P7",
    gate: "signers: one uncached signer lookup reads the same documents over 100 and 1,000 Removes before its anchor, and answers past Convex's 32,000 documents read",
    unit: "documents read a lookup, 1,000 Removes over 100",
    n: SMALL,
    m: 10 * SMALL,
    at: worst,
    atM: 1,
    bound: "<= 2",
    pass,
    rows,
  })}\n`,
);
process.exitCode = pass ? 0 : 1;
