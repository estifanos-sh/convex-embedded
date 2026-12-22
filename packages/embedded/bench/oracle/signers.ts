/**
 * `node node_modules/.cache/oracle-build/signers.mjs`: one uncached signer lookup
 * (`component/signers.ts`, `Signers.find`) over a log of `n` `Remove`s before its anchor, an
 * account's log and an audience's, at `n` of 100 and 1,000 and one past Convex's 32,000
 * documents a query reads. A frame's era counts the log's `Remove`s before its anchor (Ranked), so
 * a lookup that reads them one by one grows with the log and fails past Convex's read limit; it
 * reads what the anchor names, the same count at every length (AGENTS.md, Principle 7).
 */
import { Hasher, Hex } from "../../src/lib/digest";
import { Domain } from "../../src/lib/domain";
import { LIMITS } from "../../src/lib/limits";
import { type Entry, type Member, type Op, writeEntry } from "../../src/lib/sealed";
import { Writer } from "../../src/lib/writer";
import { Signers } from "../../src/component/signers";
import { type Ctx, Versions } from "./store";
import type { Ranked } from "../../../../docs/spec/sync/peers.yaml";

const SMALL = 100;
const PAST = LIMITS.documentsRead + 1;
const DEVICE: Member = { kind: "device", key: new Uint8Array(32).fill(1) };
const ACCOUNT: Member = { kind: "account", key: new Uint8Array(32).fill(2) };
const ROOM = "spaces:signers";

/** {@link Ranked}: what one lookup read over a log of `removals`, or the failure it met. */
type Looked = { readonly read: number } | { readonly failed: string };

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
    return await Lookup.#find(store, room, log);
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
    return await Lookup.#find(store, ROOM, log);
  }

  static async #seed(
    this: void,
    ctx: Ctx,
    named: { root: string; user?: string; table?: string; row?: string },
    log: Log,
    fields: (at: number) => { member?: string; removed?: true },
  ): Promise<void> {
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
  }

  static async #find(this: void, store: Versions, room: string, log: Log): Promise<Looked> {
    const before = store.counted.read;
    return await store.read(store.now, async (ctx) => {
      try {
        const signers: Signers = Reflect.construct(Signers, [ctx]);
        const found = await signers.find({
          room,
          anchor: log.entries.length,
          log: log.tip,
          account: 1,
          device: 1,
        });
        if (found === undefined) return { failed: "no signer found" };
        if (found.era.removals !== log.entries.length - 1)
          return { failed: `era ${found.era.removals} removals, not ${log.entries.length - 1}` };
        return { read: store.counted.read - before };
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
] as const)
  rows.push({ log, small: await look(SMALL), big: await look(10 * SMALL), past: await look(PAST) });
const growth = (row: (typeof rows)[number]): number =>
  "read" in row.small && "read" in row.big ? row.big.read / row.small.read : Infinity;
const worst = Math.max(...rows.map(growth));
const pass =
  worst <= 2 && rows.every(({ past }) => "read" in past && past.read <= LIMITS.documentsRead);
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
