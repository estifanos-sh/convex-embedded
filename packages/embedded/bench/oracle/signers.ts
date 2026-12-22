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
import { DocumentSize } from "../../src/lib/size";
import { SUITES } from "../../src/lib/suite";
import { type Entry, type Member, type Op, writeEntry, writeWrap } from "../../src/lib/sealed";
import { Writer } from "../../src/lib/writer";
import { type Append, Keyrings, SIGNED_ENTRY } from "../../src/component/keyring";
import type { Decision } from "../../src/component/carrier";
import { Reaper } from "../../src/component/reaper";
import { Named } from "../../src/component/named";
import { Staged } from "../../src/component/staged";
import { Standings } from "../../src/component/standings";
import { Signers } from "../../src/component/signers";
import { ConvexError } from "convex/values";
import { type Ctx, Versions } from "./store";
import type { Ranked } from "../../../../docs/spec/sync/peers.yaml";
import type { Borne, Paged } from "../../../../docs/spec/sync/keys.yaml";

const SMALL = 100;
const PAST = LIMITS.documentsRead + 1;
const DEVICE: Member = { kind: "device", key: new Uint8Array(32).fill(1) };
const ACCOUNT: Member = { kind: "account", key: new Uint8Array(32).fill(2) };
const ROOM = "spaces:signers";
/** The rows of a page the lookups below carry, within every call kind's (docs/spec/sync/keys.yaml,
 * Paged). */
const PAGE = LIMITS.indexRanges / 8;
/** {@link Lookup.wrapped}'s stagings at a joined run's positions, each turned one place past the
 * last, so 64 × {@link PAGE} of their rows pass Convex's 32,000 documents a call reads. */
const LOSING = 64;
/** {@link Lookup.positions}'s full-width losing runs. */
const RUNS = 4;

/** {@link Paged}: an append's kind, by what its rows are. */
type Call = "root" | "add" | "wrap" | "key";
/** {@link Paged}: the index ranges a call of each kind reads besides its rows, as the device
 * states them (`crates/kernel/src/handlers/meter.rs`, `Appending`): a call's log's head, the
 * caller's account and standing, the signer's seat and the anchor's log; a page of `Add`s the
 * head's rewrite and a successor's keyring and `Succeeds` entry; a staging's page its staging, the
 * device's live staging, the staging's rewrite and the generation's entry; a `Key`'s call the
 * head's rewrite, the log's tip, the staging's three, the row's keyrings three times and a
 * successor's first its keyring, `Succeeds` entry, prefix, signer's account seat, account and
 * that keyring's rewrite. A root's own call, which rides the replay, its head, its owner's log,
 * the row's keyrings twice, the signer's seat, its member's standing and its head's rewrite. */
const OWN: Record<Call, number> = { root: 7, add: 8, wrap: 9, key: 19 };
/** {@link Lookup.removes}: two other devices' live stagings of the keyring. */
const RIVALS = ["rival 0", "rival 1"];
/** {@link Paged}: the index ranges a row reads at most. */
const ROW = 4;
/** {@link Paged}: the rows a call of each kind carries, what Convex's index ranges leave past its
 * own at {@link ROW} a row. */
const ROWS: Record<Call, number> = {
  root: 1,
  add: Math.floor((LIMITS.indexRanges - OWN.add) / ROW),
  wrap: Math.floor((LIMITS.indexRanges - OWN.wrap) / ROW),
  key: Math.floor((LIMITS.indexRanges - OWN.key) / ROW),
};
/** {@link Borne}: one transaction's call, its rows, and the index ranges Convex counted. */
type Spent = { readonly kind: Call; readonly rows: number; readonly ranges: number };
/** {@link Borne}: what each transaction of a push's root spent, or the failure one met. */
type Trailed = { readonly spent: readonly Spent[] } | { readonly failed: string };

/** {@link Paged}: what one call read, with the index ranges Convex counts it reading, or the
 * failure it met. */
type Measured =
  | { readonly read: number; readonly ranges: number; readonly queries: number }
  | { readonly failed: string };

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
    const competed = await Lookup.#competed(competitors, DEVICE);
    if ("failed" in competed) return competed;
    return await Lookup.#find(competed.store, ROOM, competed.anchored);
  }

  /** {@link Lookup.staged}'s log, paged whole by a member of its audience
   * (docs/spec/sync/keys.yaml, Appended): the page holds each of its positions' rows once, the
   * joined run's at its `Remove`. */
  static async paged(this: void, competitors: number, removing = DEVICE): Promise<Looked> {
    const competed = await Lookup.#competed(competitors, removing);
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

  /** {@link Lookup.paged} beside competitors that each remove the reader's own account, whose seat
   * the page reads by that account's newest logged entry (docs/spec/sync/keys.yaml, Sealer). */
  static async seated(this: void, competitors: number): Promise<Looked> {
    return await Lookup.paged(competitors, ACCOUNT);
  }

  static async #competed(
    this: void,
    competitors: number,
    removing: Member,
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
      await ctx.db.insert("standings", {
        keyring,
        member: Hex.encode(ACCOUNT.key),
        appended: { at: 0, seat: "member" },
        ...(removing === ACCOUNT
          ? {
              pending: {
                from: 1,
                runs: Array.from({ length: competitors }, (_, at) => ({
                  key: `competitor ${at}`,
                  run: 1,
                  at: 1,
                })),
              },
            }
          : {}),
      });
      for (let at = 0; at < competitors; at++)
        await ctx.db.insert("entries", {
          ...row,
          member: Hex.encode(removing.key),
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

  /** A page of {@link PAGE} staged wraps to an audience's {@link PAGE} members beside
   * {@link LOSING} stagings of other generations not yet deleted that each remove every one of
   * them at the positions of a joined run that removed {@link PAGE} others
   * (docs/spec/sync/keys.yaml, Paged, Staged): the index ranges the page's seat and wrap reads
   * spend, two a wrap. */
  static async wrapped(this: void): Promise<Looked> {
    const store = new Versions();
    store.unlimited = true;
    const [members, others] = [1, PAGE + 1].map((first) =>
      Array.from({ length: PAGE }, (_, at) => {
        const key = new Uint8Array(32);
        new DataView(key.buffer).setUint32(0, first + at);
        return Hex.encode(key);
      }),
    );
    if (members === undefined || others === undefined) return { failed: "no members" };
    const joined = 2 * PAGE + 1;
    const length = 3 * PAGE + 2;
    const bytes = new ArrayBuffer(8);
    const keyring = await store.write(async (ctx) => {
      const id = await ctx.db.insert("keyrings", {
        root: "audience",
        table: "spaces",
        row: ROOM,
        head: Hex.encode(new Uint8Array(32)),
        length,
        generations: 1,
        removals: PAGE,
        members: PAGE,
        status: { kind: "staged" },
      });
      const row = { keyring: id, bytes, generations: 0, removals: 0 };
      await ctx.db.insert("entries", { ...row, at: 0, member: Hex.encode(ACCOUNT.key) });
      for (const [at, member] of members.entries()) {
        const other = others[at] ?? member;
        await ctx.db.insert("entries", { ...row, at: at + 1, member });
        await ctx.db.insert("entries", { ...row, at: PAGE + 1 + at, member: other });
        const removed = {
          ...row,
          at: joined + at,
          removed: true as const,
          removals: at + 1,
          run: 1,
        };
        await ctx.db.insert("entries", { ...removed, member: other, staged: "winner" });
        for (let turn = 0; turn < LOSING; turn++)
          await ctx.db.insert("entries", {
            ...removed,
            member: members[(at + turn) % PAGE] ?? member,
            staged: `loser ${turn}`,
          });
        await ctx.db.insert("standings", {
          keyring: id,
          member,
          appended: { at: at + 1, seat: "member" },
          pending: {
            from: joined,
            runs: Array.from({ length: LOSING }, (_, turn) => ({
              key: `loser ${turn}`,
              run: 1,
              at: joined + ((at - turn + PAGE) % PAGE),
            })),
          },
        });
        await ctx.db.insert("standings", {
          keyring: id,
          member: other,
          appended: { at: PAGE + 1 + at, seat: "member" },
          pending: { from: joined, runs: [{ key: "winner", run: 1, at: joined + at }] },
        });
      }
      await ctx.db.insert("entries", {
        ...row,
        at: length - 1,
        generations: 1,
        removals: PAGE,
        key: "winner",
        run: 1,
        after: { staged: "winner", run: 1 },
      });
      return id;
    });
    const wrap = Writer.encode((out) =>
      writeWrap(out, { suite: 2, enc: new Uint8Array(32), sealed: new Uint8Array(48) }),
    ).slice().buffer;
    const key = Hex.encode(new Uint8Array(32).fill(4));
    store.unlimited = false;
    const before = { ...store.counted };
    try {
      await store.write(async (ctx) => {
        const head = await ctx.db.get("keyrings", keyring);
        if (head === null) throw new Error("no keyring");
        const named: Named = Reflect.construct(Named, [ctx, head, false]);
        const staged: Staged = Reflect.construct(Staged, [
          ctx,
          head,
          named,
          Reflect.construct(Standings, [ctx]),
        ]);
        await staged.stage(
          key,
          Hex.encode(DEVICE.key),
          Hex.encode(ACCOUNT.key),
          members.map((member) => ({
            key,
            kind: "device" as const,
            member,
            recipient: new ArrayBuffer(32),
            bytes: wrap,
          })),
          [],
        );
      });
    } catch (error) {
      return { failed: error instanceof Error ? error.message : String(error) };
    }
    return {
      read: store.counted.read - before.read,
      ranges: store.counted.ranges - before.ranges,
    };
  }

  /** One audience: its root naming the reader's account and `appended` adds of others, the
   * account's standing as `staged` removals past the log's end hold it (docs/spec/sync/keys.yaml,
   * Paged). */
  static async #audience(
    this: void,
    store: Versions,
    appended: number,
    staged: readonly { key: string; run: number; at: number }[],
  ): Promise<{ keyring: string; member: string }> {
    const member = Hex.encode(ACCOUNT.key);
    const bytes = new ArrayBuffer(8);
    const keyring = await store.write(async (ctx) => {
      const id = await ctx.db.insert("keyrings", {
        root: "audience",
        table: "spaces",
        row: ROOM,
        head: Hex.encode(new Uint8Array(32).fill(9)),
        length: appended + 1,
        generations: 0,
        removals: 0,
        members: appended + 1,
        status: { kind: "staged" },
      });
      const row = { keyring: id, bytes, generations: 0, removals: 0 };
      await ctx.db.insert("entries", { ...row, at: 0, member });
      for (let at = 1; at <= appended; at++)
        await ctx.db.insert("entries", { ...row, at, member: `other ${at}` });
      await ctx.db.insert("standings", {
        keyring: id,
        member,
        appended: { at: 0, seat: "member" },
        pending: { from: appended + 1, runs: [...staged] },
      });
      return id;
    });
    return { keyring, member };
  }

  /** A member's seat over a log of 1,000 entries naming others: one standing read
   * (docs/spec/sync/keys.yaml, Paged). */
  static async seat(this: void): Promise<Looked> {
    const store = new Versions();
    store.unlimited = true;
    const { keyring, member } = await Lookup.#audience(store, 10 * SMALL, []);
    store.unlimited = false;
    return await store.read(store.now, async (ctx) => {
      const head = await ctx.db.get("keyrings", keyring);
      if (head === null) return { failed: "no keyring" };
      const counted = { ...store.counted };
      const named: Named = Reflect.construct(Named, [ctx, head, false]);
      if (!(await named.holds(member))) return { failed: "the reader holds no seat" };
      return {
        read: store.counted.read - counted.read,
        ranges: store.counted.ranges - counted.ranges,
      };
    });
  }

  /** A staged `Remove` of a member whose standing holds `held` removals already at the log's
   * head: refused `limitExceeded` past the bytes a standing holds with nothing written, staged
   * below it (docs/spec/sync/keys.yaml, Paged, Staged). */
  static async capped(this: void, held: number): Promise<string> {
    const store = new Versions();
    store.unlimited = true;
    const { keyring, member } = await Lookup.#audience(
      store,
      1,
      Array.from({ length: held }, (_, at) => ({ key: Lookup.#hex(at), run: 1, at: 2 + at })),
    );
    store.unlimited = false;
    const key = Lookup.#hex(held);
    const outcome = await Lookup.#remove(store, keyring, member, key, new Uint8Array(32).fill(9));
    return `${outcome}: ${await Lookup.#held(store, keyring, key)}`;
  }

  /** A loser's staged `Remove`, its staging reaped, pruned from its member's standing as the
   * reaper deletes it (docs/spec/sync/keys.yaml, Retained, Paged). */
  static async pruned(this: void): Promise<string> {
    const store = new Versions();
    store.unlimited = true;
    const key = "lost";
    const { keyring, member } = await Lookup.#audience(store, 1, [{ key, run: 1, at: 2 }]);
    await store.write(async (ctx) => {
      await ctx.db.insert("entries", {
        keyring,
        at: 2,
        bytes: new ArrayBuffer(8),
        generations: 0,
        removals: 1,
        member,
        removed: true,
        staged: key,
        run: 1,
      });
      await ctx.db.insert("stagings", {
        keyring,
        key,
        device: Hex.encode(DEVICE.key),
        account: member,
        staged: 0,
        state: "reaped",
        run: 1,
        base: Hex.encode(new Uint8Array(32).fill(9)),
        from: 2,
        count: 1,
        tip: Hex.encode(new Uint8Array(32).fill(7)),
      });
    });
    store.unlimited = false;
    try {
      await store.write(async (ctx) => {
        const reaper: Reaper = Reflect.construct(Reaper, [ctx]);
        const step: unknown = Reflect.get(reaper, "step");
        if (typeof step === "function") await Reflect.apply(step, reaper, [keyring]);
      });
    } catch (error) {
      return `failed: ${error instanceof Error ? error.message : String(error)}`;
    }
    return await Lookup.#held(store, keyring, key);
  }

  /** The removals the audience's standings hold and the entries `key` staged. */
  static async #held(this: void, store: Versions, keyring: string, key: string): Promise<string> {
    return await store.read(store.now, async (ctx) => {
      let held = 0;
      for (const doc of await ctx.db.query("standings").collect()) {
        const { pending: removal } = doc;
        if (
          doc.keyring === keyring &&
          typeof removal === "object" &&
          removal !== null &&
          "runs" in removal &&
          Array.isArray(removal.runs)
        )
          held += removal.runs.length;
      }
      let staged = 0;
      for (const doc of await ctx.db.query("entries").collect())
        if (doc.keyring === keyring && doc.staged === key) staged += 1;
      return `${held} held, ${staged} staged`;
    });
  }

  /** A page of `members` staged wraps beside `runs` stagings of other generations not yet
   * deleted, each a full-width run removing every one of them at a position of its own, each
   * position an entry appended since (docs/spec/sync/keys.yaml, Paged, Staged): the index ranges
   * and documents the page reads. */
  static async positions(this: void, members: number, runs: number): Promise<Looked> {
    const store = new Versions();
    store.unlimited = true;
    const named = Array.from({ length: members }, (_, at) => Lookup.#hex(at));
    const from = members + 1;
    const keyring = await store.write(async (ctx) => {
      const id = await ctx.db.insert("keyrings", {
        root: "audience",
        table: "spaces",
        row: ROOM,
        head: Hex.encode(new Uint8Array(32)),
        length: from + members,
        generations: 0,
        removals: 0,
        members,
        status: { kind: "staged" },
      });
      const row = { keyring: id, bytes: new ArrayBuffer(8), generations: 0, removals: 0 };
      await ctx.db.insert("entries", { ...row, at: 0, member: Hex.encode(ACCOUNT.key) });
      for (const [at, member] of named.entries()) {
        await ctx.db.insert("entries", { ...row, at: at + 1, member });
        await ctx.db.insert("entries", { ...row, at: from + at, member: `other ${at}` });
        await ctx.db.insert("standings", {
          keyring: id,
          member,
          appended: { at: at + 1, seat: "member" },
          ...(runs === 0
            ? {}
            : {
                pending: {
                  from,
                  runs: Array.from({ length: runs }, (_, run) => ({
                    key: `loser ${run}`,
                    run: 1,
                    at: from + at,
                  })),
                },
              }),
        });
        for (let run = 0; run < runs; run++)
          await ctx.db.insert("entries", {
            ...row,
            at: from + at,
            member,
            removed: true,
            staged: `loser ${run}`,
            run: 1,
          });
      }
      return id;
    });
    return await Lookup.#page(store, keyring, named);
  }

  /** A staged run of `rows` `Remove`s, each of a member whose standing holds a staging at an
   * earlier base of its own the log has moved past, an entry appended there, and whom two other
   * devices' live stagings wrap (docs/spec/sync/keys.yaml, Paged, Staged): the index ranges and
   * documents the page reads. */
  static async removes(this: void, rows: number): Promise<Measured> {
    const store = new Versions();
    store.unlimited = true;
    const named = Array.from({ length: rows }, (_, at) => Lookup.#hex(at));
    const from = rows + 1;
    const keyring = await store.write(async (ctx) => {
      const id = await ctx.db.insert("keyrings", {
        root: "audience",
        table: "spaces",
        row: ROOM,
        head: Hex.encode(new Uint8Array(32)),
        length: from + rows,
        generations: 0,
        removals: 0,
        members: rows + 1,
        status: { kind: "staged" },
      });
      const row = { keyring: id, bytes: new ArrayBuffer(8), generations: 0, removals: 0 };
      await ctx.db.insert("entries", { ...row, at: 0, member: Hex.encode(ACCOUNT.key) });
      for (const rival of RIVALS)
        await ctx.db.insert("stagings", {
          keyring: id,
          key: rival,
          device: rival,
          account: rival,
          staged: rows,
          state: "live",
          run: 0,
          base: Hex.encode(new Uint8Array(32)),
          from,
          count: 0,
          tip: Hex.encode(new Uint8Array(32)),
        });
      for (const [at, member] of named.entries()) {
        await ctx.db.insert("entries", { ...row, at: at + 1, member });
        for (const rival of RIVALS)
          await ctx.db.insert("wraps", {
            keyring: id,
            key: rival,
            kind: "account",
            member,
            recipient: new ArrayBuffer(32),
            bytes: new ArrayBuffer(8),
            generations: 0,
          });
        await ctx.db.insert("entries", { ...row, at: from + at, member: `other ${at}` });
        await ctx.db.insert("entries", {
          ...row,
          at: from + at,
          member,
          removed: true,
          staged: `loser ${at}`,
          run: 1,
        });
        await ctx.db.insert("standings", {
          keyring: id,
          member,
          appended: { at: at + 1, seat: "member" },
          pending: {
            from: from + at,
            runs: [{ key: `loser ${at}`, run: 1, at: from + at }],
          },
        });
      }
      return id;
    });
    let prev = new Uint8Array(32);
    const removes = named.map((_, at) => {
      const entry: Entry = {
        body: {
          suite: 1,
          prev,
          signer: DEVICE.key,
          op: { op: "remove", member: { kind: "device", key: Lookup.#key(at) } },
        },
        signature: new Uint8Array(64),
      };
      const digest = new Uint8Array(32).fill(0xaa);
      new DataView(digest.buffer).setUint32(0, at + 1);
      prev = digest;
      return {
        entry,
        bytes: Writer.encode((out) => writeEntry(out, entry)).slice().buffer,
        digest: Hex.encode(digest),
      };
    });
    store.unlimited = false;
    const before = { ...store.counted };
    let queries = 0;
    try {
      await store.write(async (ctx) => {
        const head = await ctx.db.get("keyrings", keyring);
        if (head === null) throw new Error("no keyring");
        const staged: Staged = Reflect.construct(Staged, [
          ctx,
          head,
          Reflect.construct(Named, [ctx, head, false]),
          Reflect.construct(Standings, [ctx]),
        ]);
        await staged.stage(
          Hex.encode(new Uint8Array(32).fill(0xfd)),
          Hex.encode(DEVICE.key),
          Hex.encode(ACCOUNT.key),
          [],
          removes,
        );
        queries = ctx.used.databaseQueries;
      });
    } catch (error) {
      return { failed: error instanceof Error ? error.message : String(error) };
    }
    return {
      read: store.counted.read - before.read,
      ranges: store.counted.ranges - before.ranges,
      queries,
    };
  }

  /** A `Key`'s call carrying `removes` `Remove`s of accounts beside its one wrap, each removed
   * member's standing holding a staging at an earlier base of its own the log has moved past
   * (docs/spec/sync/keys.yaml, Paged, Staged): the index ranges and documents the call reads. */
  static async inline(this: void, removes: number): Promise<Looked> {
    const ed25519 = { name: "Ed25519" } as const;
    const pair = await crypto.subtle.generateKey(ed25519, false, ["sign", "verify"]);
    if (!("privateKey" in pair)) return { failed: "no key pair" };
    const device = new Uint8Array(await crypto.subtle.exportKey("raw", pair.publicKey));
    const store = new Versions();
    store.unlimited = true;
    const account = new Log();
    account.append({ op: "root", name: { kind: "account", user: "u" }, member: DEVICE });
    const root = Writer.encode((out) =>
      writeEntry(out, {
        body: {
          suite: 2,
          prev: new Uint8Array(32),
          signer: DEVICE.key,
          op: {
            op: "root",
            name: { kind: "row", table: "spaces", row: ROOM, keyed: true },
            member: ACCOUNT,
          },
        },
        signature: new Uint8Array(64),
      }),
    );
    const named = Array.from({ length: removes }, (_, at) => Lookup.#hex(at));
    const from = removes + 1;
    const length = 2 * removes + 2;
    const tip = new Uint8Array(32).fill(0x77);
    const previous = Hex.encode(new Uint8Array(32).fill(0x33));
    await store.write(async (ctx) => {
      const seated = await Lookup.#seed(
        ctx,
        { root: Hex.encode(ACCOUNT.key), user: "u" },
        account,
        () => ({}),
      );
      await ctx.db.insert("seats", { keyring: seated, member: Hex.encode(device), joined: true });
      await ctx.db.insert("accounts", {
        user: "u",
        root: Hex.encode(ACCOUNT.key),
        keyring: seated,
      });
      const id = await ctx.db.insert("keyrings", {
        root: "audience",
        table: "spaces",
        row: ROOM,
        head: Hex.encode(tip),
        length,
        generations: 1,
        removals: 0,
        members: removes + 1,
        status: { kind: "keyed", key: previous },
      });
      const row = { keyring: id, bytes: new ArrayBuffer(8), generations: 0, removals: 0 };
      await ctx.db.insert("entries", {
        ...row,
        at: 0,
        bytes: root.slice().buffer,
        member: Hex.encode(ACCOUNT.key),
      });
      await ctx.db.insert("standings", {
        keyring: id,
        member: Hex.encode(ACCOUNT.key),
        appended: { at: 0, seat: "member" },
      });
      for (const [at, member] of named.entries()) {
        await ctx.db.insert("entries", { ...row, at: at + 1, member });
        await ctx.db.insert("entries", { ...row, at: from + at, member: `other ${at}` });
        await ctx.db.insert("entries", {
          ...row,
          at: from + at,
          member,
          removed: true,
          staged: `loser ${at}`,
          run: 1,
        });
        await ctx.db.insert("standings", {
          keyring: id,
          member,
          appended: { at: at + 1, seat: "member" },
          pending: { from: from + at, runs: [{ key: `loser ${at}`, run: 1, at: from + at }] },
        });
      }
      await ctx.db.insert("entries", { ...row, at: length - 1, generations: 1, key: previous });
      return id;
    });
    const anchor = { length: 1, tip: Hex.decode(account.tip) ?? new Uint8Array(32) };
    const generation = new Uint8Array(16).fill(0x44);
    const ops: Op[] = [
      ...named.map((_, at): Op => ({
        op: "remove",
        member: { kind: "account", key: Lookup.#key(at) },
      })),
      {
        op: "key",
        id: generation,
        recipient: { suite: 2, key: new Uint8Array(SUITES.get(2) ?? 0) },
        members: new Uint8Array(32),
      },
    ];
    const entries = await Lookup.#signed(pair.privateKey, device, tip, anchor, ops);
    const wrap = Writer.encode((out) =>
      writeWrap(out, { suite: 2, enc: new Uint8Array(32), sealed: new Uint8Array(48) }),
    ).slice().buffer;
    store.unlimited = false;
    const before = { ...store.counted };
    try {
      await store.write(async (ctx) => {
        const keyrings: Keyrings = Reflect.construct(Keyrings, [ctx]);
        const append: unknown = Reflect.get(keyrings, "append");
        if (typeof append !== "function") throw new Error("no append");
        await Reflect.apply(append, keyrings, [
          ctx,
          {
            principal: "u",
            root: "audience",
            entries,
            wraps: [
              {
                key: Hex.encode(generation),
                kind: "account",
                member: Hex.encode(ACCOUNT.key),
                recipient: new ArrayBuffer(32),
                bytes: wrap,
              },
            ],
            senders: [],
          },
        ]);
      });
    } catch (error) {
      return {
        failed: `${error instanceof Error ? error.message : String(error)} at ${store.counted.ranges - before.ranges} ranges`,
      };
    }
    return {
      read: store.counted.read - before.read,
      ranges: store.counted.ranges - before.ranges,
    };
  }

  /** A successor's first `Key`'s call carrying `adds` `Add`s of members the log it succeeds
   * named at its prefix and a wrap to each, every one of them removed past the prefix by one
   * joined run at one base, or where `readded` is set by `Remove`s appended past the prefix and
   * `readded` of them added again after (docs/spec/sync/keys.yaml, Succeeded, Paged): the index
   * ranges and documents the call reads, each member's standing in the old log, and its seat at
   * the prefix, read once. */
  static async succeeded(
    this: void,
    adds: number,
    readded?: number,
    keyed = true,
  ): Promise<Measured> {
    const ed25519 = { name: "Ed25519" } as const;
    const pair = await crypto.subtle.generateKey(ed25519, false, ["sign", "verify"]);
    if (!("privateKey" in pair)) return { failed: "no key pair" };
    const device = new Uint8Array(await crypto.subtle.exportKey("raw", pair.publicKey));
    const store = new Versions();
    store.unlimited = true;
    const account = new Log();
    account.append({ op: "root", name: { kind: "account", user: "u" }, member: DEVICE });
    const encode = (op: Op): ArrayBuffer =>
      Writer.encode((out) =>
        writeEntry(out, {
          body: { suite: 2, prev: new Uint8Array(32), signer: device, op },
          signature: new Uint8Array(64),
        }),
      ).slice().buffer;
    const recipient = { suite: 2, key: new Uint8Array(SUITES.get(2) ?? 0) };
    const named = Array.from({ length: adds }, (_, at) => Lookup.#hex(at));
    const prefix = adds + 1;
    const tip = new Uint8Array(32).fill(0x55);
    const run = { staged: Hex.encode(new Uint8Array(16).fill(0x22)), run: 1 };
    await store.write(async (ctx) => {
      const seated = await Lookup.#seed(
        ctx,
        { root: Hex.encode(ACCOUNT.key), user: "u" },
        account,
        () => ({}),
      );
      await ctx.db.insert("seats", { keyring: seated, member: Hex.encode(device), joined: true });
      await ctx.db.insert("accounts", {
        user: "u",
        root: Hex.encode(ACCOUNT.key),
        keyring: seated,
      });
      const old = await ctx.db.insert("keyrings", {
        root: "old",
        table: "spaces",
        row: ROOM,
        head: Hex.encode(new Uint8Array(32).fill(0x66)),
        length: prefix + adds + (readded ?? 0) + 1,
        generations: 1,
        removals: adds,
        members: 1 + (readded ?? 0),
        status: { kind: "keyed", key: run.staged },
      });
      const row = { keyring: old, bytes: new ArrayBuffer(8), generations: 0, removals: 0 };
      const root = Hex.encode(ACCOUNT.key);
      await ctx.db.insert("entries", { ...row, at: 0, member: root });
      await ctx.db.insert("standings", {
        keyring: old,
        member: root,
        appended: { at: 0, seat: "member" },
      });
      for (const [at, member] of named.entries()) {
        await ctx.db.insert("entries", { ...row, at: at + 1, member });
        const removed = encode({ op: "remove", member: { kind: "account", key: Lookup.#key(at) } });
        if (readded === undefined) {
          await ctx.db.insert("entries", {
            ...row,
            at: prefix + at,
            bytes: removed,
            member,
            removed: true,
            staged: run.staged,
            run: run.run,
          });
          await ctx.db.insert("standings", {
            keyring: old,
            member,
            appended: { at: at + 1, seat: "member" },
            pending: { from: prefix, runs: [{ key: run.staged, run: run.run, at: prefix + at }] },
          });
          continue;
        }
        await ctx.db.insert("entries", {
          ...row,
          at: prefix + at,
          bytes: removed,
          member,
          removed: true,
        });
        const again = at < readded ? prefix + adds + at : undefined;
        if (again !== undefined)
          await ctx.db.insert("entries", {
            ...row,
            at: again,
            bytes: encode({
              op: "add",
              member: { kind: "account", key: Lookup.#key(at) },
              via: [],
            }),
            member,
          });
        await ctx.db.insert("standings", {
          keyring: old,
          member,
          appended:
            again === undefined
              ? { at: prefix + at, seat: "removed", seated: at + 1 }
              : { at: again, seat: "member" },
        });
      }
      await ctx.db.insert("entries", {
        ...row,
        at: prefix + adds + (readded ?? 0),
        bytes: encode({
          op: "key",
          id: new Uint8Array(16).fill(0x22),
          recipient,
          members: new Uint8Array(32),
        }),
        generations: 1,
        key: run.staged,
        ...(readded === undefined ? { run: run.run, after: run } : {}),
      });
      const successor = await ctx.db.insert("keyrings", {
        root: "successor",
        table: "spaces",
        row: ROOM,
        head: Hex.encode(tip),
        length: 2,
        generations: 0,
        removals: 0,
        members: 1,
        succeeds: "old",
        status: { kind: "staged" },
      });
      const fresh = { ...row, keyring: successor };
      await ctx.db.insert("entries", {
        ...fresh,
        at: 0,
        bytes: encode({
          op: "root",
          name: { kind: "row", table: "spaces", row: ROOM, keyed: true },
          member: ACCOUNT,
        }),
        member: root,
      });
      await ctx.db.insert("entries", {
        ...fresh,
        at: 1,
        bytes: encode({
          op: "succeeds",
          root: new Uint8Array(32),
          length: prefix,
          tip: new Uint8Array(32),
          successions: 0,
          generations: 0,
        }),
      });
      await ctx.db.insert("standings", {
        keyring: successor,
        member: root,
        appended: { at: 0, seat: "member" },
      });
    });
    const generation = new Uint8Array(16).fill(0x44);
    const entries = await Lookup.#signed(
      pair.privateKey,
      device,
      tip,
      { length: 1, tip: Hex.decode(account.tip) ?? new Uint8Array(32) },
      [
        ...named.map((_, at): Op => ({
          op: "add",
          member: { kind: "account", key: Lookup.#key(at) },
          via: [],
        })),
        ...(keyed
          ? [{ op: "key", id: generation, recipient, members: new Uint8Array(32) } as const]
          : []),
      ],
    );
    const wrap = Writer.encode((out) =>
      writeWrap(out, { suite: 2, enc: new Uint8Array(32), sealed: new Uint8Array(48) }),
    ).slice().buffer;
    store.unlimited = false;
    const before = { ...store.counted };
    let queries = 0;
    try {
      await store.write(async (ctx) => {
        const call: Append = {
          principal: "u",
          root: "successor",
          entries,
          wraps: keyed
            ? [Hex.encode(ACCOUNT.key), ...named].map((member) => ({
                key: Hex.encode(generation),
                kind: "account" as const,
                member,
                recipient: new ArrayBuffer(32),
                bytes: wrap,
              }))
            : [],
          senders: [],
        };
        await Lookup.#append(ctx, call);
        queries = ctx.used.databaseQueries;
      });
    } catch (error) {
      return {
        failed: `${error instanceof Error ? error.message : String(error)} at ${store.counted.ranges - before.ranges} ranges`,
      };
    }
    return {
      read: store.counted.read - before.read,
      ranges: store.counted.ranges - before.ranges,
      queries,
    };
  }

  /** A push carrying an audience's root naming `members` accounts besides its own, the root
   * riding the transaction that replays the carrier's insert and its pages through its first
   * `Key` trailing as the device's own calls, each cut as the device cuts it
   * (docs/spec/sync/keys.yaml, Borne, Paged): each transaction's call, rows and the index ranges
   * Convex counts it reading, or the failure one met. */
  static async borne(this: void, members: number): Promise<Trailed> {
    const ed25519 = { name: "Ed25519" } as const;
    const pair = await crypto.subtle.generateKey(ed25519, false, ["sign", "verify"]);
    if (!("privateKey" in pair)) return { failed: "no key pair" };
    const device = new Uint8Array(await crypto.subtle.exportKey("raw", pair.publicKey));
    const store = new Versions();
    store.unlimited = true;
    const account = new Log();
    account.append({ op: "root", name: { kind: "account", user: "u" }, member: DEVICE });
    await store.write(async (ctx) => {
      const seated = await Lookup.#seed(
        ctx,
        { root: Hex.encode(ACCOUNT.key), user: "u" },
        account,
        () => ({}),
      );
      await ctx.db.insert("seats", { keyring: seated, member: Hex.encode(device), joined: true });
      await ctx.db.insert("accounts", {
        user: "u",
        root: Hex.encode(ACCOUNT.key),
        keyring: seated,
      });
    });
    const recipient = { suite: 2, key: new Uint8Array(SUITES.get(2) ?? 0) };
    const generation = new Uint8Array(16).fill(0x44);
    const named = Array.from({ length: members }, (_, at) => Lookup.#key(at));
    const [first, ...entries] = await Lookup.#signed(
      pair.privateKey,
      device,
      new Uint8Array(32),
      { length: 1, tip: Hex.decode(account.tip) ?? new Uint8Array(32) },
      [
        {
          op: "root",
          name: { kind: "row", table: "spaces", row: ROOM, keyed: true },
          member: ACCOUNT,
        },
        ...named.map((key): Op => ({ op: "add", member: { kind: "account", key }, via: [] })),
        { op: "key", id: generation, recipient, members: new Uint8Array(32) },
      ],
    );
    const key = entries.pop();
    if (first === undefined || key === undefined) return { failed: "no root" };
    const root = Hex.encode(new Hasher(Domain.SEAL_ENTRY).fixed(new Uint8Array(first)).finish());
    const bytes = Writer.encode((out) =>
      writeWrap(out, { suite: 2, enc: new Uint8Array(32), sealed: new Uint8Array(48) }),
    ).slice().buffer;
    const wraps = [ACCOUNT.key, ...named].map((member) => ({
      key: Hex.encode(generation),
      kind: "account" as const,
      member: Hex.encode(member),
      recipient: new ArrayBuffer(32),
      bytes,
      filed: true as const,
    }));
    const stage = { key: Hex.encode(generation), device: Hex.encode(device), entries: [] };
    const carried: Append = { principal: "u", entries: [first], wraps: [], senders: [] };
    const trailing: Array<{ kind: Call; call: Append }> = [];
    for (let at = 0; at < entries.length; at += ROWS.add)
      trailing.push({
        kind: "add",
        call: {
          principal: "u",
          root,
          entries: entries.slice(at, at + ROWS.add),
          wraps: [],
          senders: [],
        },
      });
    const staged = Math.max(0, wraps.length - (ROWS.key - 1));
    for (let at = 0; at < staged; at += ROWS.wrap)
      trailing.push({
        kind: "wrap",
        call: {
          principal: "u",
          root,
          entries: [],
          wraps: wraps.slice(at, Math.min(at + ROWS.wrap, staged)),
          senders: [],
          stage,
        },
      });
    trailing.push({
      kind: "key",
      call: {
        principal: "u",
        root,
        entries: [key],
        wraps: wraps.slice(staged),
        senders: [],
        stage,
      },
    });
    store.unlimited = false;
    const spent: Spent[] = [];
    const decided: Decision = { kind: "rooted", calls: [carried] };
    for (const { kind, call } of [{ kind: "root" as const, call: carried }, ...trailing]) {
      try {
        const ranges = await store.write(async (ctx) => {
          await Lookup.#append(ctx, call, kind === "root" ? decided : undefined);
          return ctx.used.databaseQueries;
        });
        spent.push({ kind, rows: call.entries.length + call.wraps.length, ranges });
      } catch (error) {
        return {
          failed: `${kind} after ${spent.length} calls: ${error instanceof Error ? error.message : String(error)}`,
        };
      }
    }
    return { spent };
  }

  /** `call` appended in the transaction of `ctx` as the deployment appends it, a push's root's
   * own call after `unfiled` where `decided` carries it (docs/spec/sync/keys.yaml, Borne). */
  static async #append(this: void, ctx: Ctx, call: Append, decided?: Decision): Promise<void> {
    const keyrings: Keyrings = Reflect.construct(Keyrings, [ctx]);
    const append: unknown = Reflect.get(keyrings, "append");
    if (typeof append !== "function") throw new Error("no append");
    for (const each of decided === undefined ? [call] : await keyrings.unfiled([call]))
      await Reflect.apply(append, keyrings, [ctx, each, decided]);
  }

  /** `ops` as entries `device` signs, chained from `tip`. */
  static async #signed(
    this: void,
    key: CryptoKey,
    device: Uint8Array,
    tip: Uint8Array,
    anchor: { length: number; tip: Uint8Array },
    ops: readonly Op[],
  ): Promise<ArrayBuffer[]> {
    let prev: Uint8Array = tip;
    const entries: ArrayBuffer[] = [];
    for (const op of ops) {
      const entry: Entry = {
        body: { suite: 2, prev, signer: device, op, anchor },
        signature: new Uint8Array(64),
      };
      const bytes = Writer.encode((out) => writeEntry(out, entry)).slice();
      const body = bytes.subarray(0, bytes.length - 64);
      const message = new Uint8Array(SIGNED_ENTRY.length + body.length);
      message.set(SIGNED_ENTRY);
      message.set(body, SIGNED_ENTRY.length);
      bytes.set(
        new Uint8Array(await crypto.subtle.sign({ name: "Ed25519" }, key, message)),
        body.length,
      );
      prev = new Hasher(Domain.SEAL_ENTRY).fixed(bytes).finish();
      entries.push(bytes.buffer);
    }
    return entries;
  }

  /** The position an account departed an audience's log at, where its entries are a `Remove`
   * alone, a seat and a `Remove`, a seat and two `Remove`s, each appended, and a seat and a staged
   * `Remove` an entry appended past names as joined (docs/spec/sync/keys.yaml, Appended, Paged):
   * none, 1, 2 and 1. */
  static async departed(this: void): Promise<string> {
    const store = new Versions();
    store.unlimited = true;
    const member = Hex.encode(ACCOUNT.key);
    const shapes = [["removed"], ["member", "removed"], ["member", "removed", "removed"]] as const;
    const departed: string[] = [];
    for (const [index, seats] of [...shapes, ["member"] as const].entries()) {
      const joined = index === shapes.length;
      const keyring = await store.write(async (ctx) => {
        const id = await ctx.db.insert("keyrings", {
          root: `audience ${index}`,
          table: "spaces",
          row: ROOM,
          head: Hex.encode(new Uint8Array(32)),
          length: joined ? 3 : seats.length,
          generations: 0,
          removals: 1,
          members: 1,
          status: { kind: "staged" },
        });
        const row = { keyring: id, bytes: new ArrayBuffer(8), generations: 0, removals: 0 };
        if (seats[0] === "removed")
          await ctx.db.insert("entries", { ...row, at: 0, member: "other" });
        const head = await ctx.db.get("keyrings", id);
        if (head === null) throw new Error("no keyring");
        const named: Named = Reflect.construct(Named, [ctx, head, false]);
        const standings: Standings = Reflect.construct(Standings, [ctx]);
        const from = seats[0] === "removed" ? 1 : 0;
        for (const [at, seat] of seats.entries()) {
          await ctx.db.insert("entries", {
            ...row,
            at: from + at,
            member,
            ...(seat === "removed" ? { removed: true as const } : {}),
          });
          const append: unknown = Reflect.get(standings, "append");
          if (typeof append !== "function") throw new Error("no append");
          await Reflect.apply(append, standings, [named, id, member, from + at, seat]);
        }
        if (joined) {
          const staged = { staged: "joined", run: 1 };
          await ctx.db.insert("entries", { ...row, ...staged, at: 1, member, removed: true });
          await ctx.db.insert("entries", { ...row, at: 2, after: staged });
          const held = await named.held(member);
          if (held === null) throw new Error("no standing");
          await ctx.db.patch("standings", held._id, {
            pending: { from: 1, runs: [{ key: "joined", run: 1, at: 1 }] },
          });
        }
        return id;
      });
      departed.push(
        await store.read(store.now, async (ctx) => {
          const head = await ctx.db.get("keyrings", keyring);
          if (head === null) return "no keyring";
          const named: Named = Reflect.construct(Named, [ctx, head, false]);
          return String((await named.departed(member)) ?? "none");
        }),
      );
    }
    return departed.join(",");
  }

  /** A page of {@link PAGE} staged wraps to members each held at the bytes a standing holds by
   * stagings at the log's head (docs/spec/sync/keys.yaml, Paged): read within Convex's bytes. */
  static async share(this: void): Promise<Looked> {
    const store = new Versions();
    store.unlimited = true;
    const named = Array.from({ length: PAGE }, (_, at) => Lookup.#hex(at));
    const held = Lookup.held();
    const length = PAGE + 1;
    const keyring = await store.write(async (ctx) => {
      const id = await ctx.db.insert("keyrings", {
        root: "audience",
        table: "spaces",
        row: ROOM,
        head: Hex.encode(new Uint8Array(32)),
        length,
        generations: 0,
        removals: 0,
        members: PAGE,
        status: { kind: "staged" },
      });
      const row = { keyring: id, bytes: new ArrayBuffer(8), generations: 0, removals: 0 };
      await ctx.db.insert("entries", { ...row, at: 0, member: Hex.encode(ACCOUNT.key) });
      for (const [at, member] of named.entries()) {
        await ctx.db.insert("entries", { ...row, at: at + 1, member });
        await ctx.db.insert("standings", {
          keyring: id,
          member,
          appended: { at: at + 1, seat: "member" },
          pending: {
            from: length,
            runs: Array.from({ length: held }, (_, run) => ({
              key: Lookup.#hex(PAGE + run),
              run: Number.MAX_SAFE_INTEGER,
              at: length + at,
            })),
          },
        });
      }
      return id;
    });
    return await Lookup.#page(store, keyring, named);
  }

  /** A member's staged `Remove` in each of `rounds` stagings, the log moving past each before
   * the next (docs/spec/sync/keys.yaml, Paged, Staged): the removals its standing then holds. */
  static async rounds(this: void, rounds: number): Promise<string> {
    const store = new Versions();
    store.unlimited = true;
    const { keyring, member } = await Lookup.#audience(store, 1, []);
    for (let round = 0; round < rounds; round++) {
      const prev = new Uint8Array(32);
      new DataView(prev.buffer).setUint32(0, round + 1);
      await store.write(async (ctx) => {
        const head = await ctx.db.get("keyrings", keyring);
        const length = head?.length;
        if (typeof length !== "number") throw new Error("no keyring");
        await ctx.db.insert("entries", {
          keyring,
          at: length,
          bytes: new ArrayBuffer(8),
          generations: 0,
          removals: 0,
          member: `other ${length}`,
        });
        await ctx.db.patch("keyrings", keyring, {
          length: length + 1,
          head: Hex.encode(prev),
        });
      });
      const outcome = await Lookup.#remove(store, keyring, member, Lookup.#hex(round), prev);
      if (outcome !== "staged") return `round ${round}: ${outcome}`;
    }
    return await Lookup.#held(store, keyring, Lookup.#hex(rounds - 1));
  }

  /** The most staged `Remove`s a standing holds at Convex's longest id, each generation and
   * member 64 hex digits (docs/spec/sync/keys.yaml, Paged). */
  static held(this: void): number {
    let held = 0;
    while (Lookup.#standing(held + 1) <= LIMITS.bytesRead / LIMITS.indexRanges) held += 1;
    return held;
  }

  static #standing(this: void, runs: number): number {
    return DocumentSize.measure(
      {
        keyring: "k".repeat(LIMITS.longestId),
        member: Lookup.#hex(0),
        appended: { at: Number.MAX_SAFE_INTEGER, seat: "removed" },
        pending: {
          from: Number.MAX_SAFE_INTEGER,
          runs: Array.from({ length: runs }, (_, run) => ({
            key: Lookup.#hex(run),
            run: Number.MAX_SAFE_INTEGER,
            at: Number.MAX_SAFE_INTEGER,
          })),
        },
      },
      LIMITS.longestId,
    );
  }

  static #hex(this: void, at: number): string {
    return Hex.encode(Lookup.#key(at));
  }

  static #key(this: void, at: number): Uint8Array {
    const key = new Uint8Array(32);
    new DataView(key.buffer).setUint32(0, at + 1);
    return key;
  }

  /** One staged `Remove` of `member` in a staging of generation `key`, its run at the log's head. */
  static async #remove(
    this: void,
    store: Versions,
    keyring: string,
    member: string,
    key: string,
    prev: Uint8Array,
  ): Promise<string> {
    const entry: Entry = {
      body: { suite: 1, prev, signer: DEVICE.key, op: { op: "remove", member: ACCOUNT } },
      signature: new Uint8Array(64),
    };
    const bytes = Writer.encode((out) => writeEntry(out, entry)).slice().buffer;
    return await store
      .write(async (ctx) => {
        const head = await ctx.db.get("keyrings", keyring);
        if (head === null) throw new Error("no keyring");
        const named: Named = Reflect.construct(Named, [ctx, head, false]);
        const staged: Staged = Reflect.construct(Staged, [
          ctx,
          head,
          named,
          Reflect.construct(Standings, [ctx]),
        ]);
        await staged.stage(
          key,
          Hex.encode(DEVICE.key),
          member,
          [],
          [{ entry, bytes, digest: Hex.encode(new Uint8Array(32).fill(6)) }],
        );
      })
      .then(
        () => "staged",
        (error: unknown) =>
          error instanceof ConvexError &&
          typeof error.data === "object" &&
          error.data !== null &&
          "refusal" in error.data
            ? String(error.data.refusal)
            : `failed: ${error instanceof Error ? error.message : String(error)}`,
      );
  }

  /** A page of staged wraps to `members`: the index ranges and documents it reads. */
  static async #page(
    this: void,
    store: Versions,
    keyring: string,
    members: readonly string[],
  ): Promise<Looked> {
    const wrap = Writer.encode((out) =>
      writeWrap(out, { suite: 2, enc: new Uint8Array(32), sealed: new Uint8Array(48) }),
    ).slice().buffer;
    const key = Hex.encode(new Uint8Array(32).fill(0xfe));
    store.unlimited = false;
    const before = { ...store.counted };
    try {
      await store.write(async (ctx) => {
        const head = await ctx.db.get("keyrings", keyring);
        if (head === null) throw new Error("no keyring");
        const named: Named = Reflect.construct(Named, [ctx, head, false]);
        const staged: Staged = Reflect.construct(Staged, [
          ctx,
          head,
          named,
          Reflect.construct(Standings, [ctx]),
        ]);
        await staged.stage(
          key,
          Hex.encode(DEVICE.key),
          Hex.encode(ACCOUNT.key),
          members.map((member) => ({
            key,
            kind: "device" as const,
            member,
            recipient: new ArrayBuffer(32),
            bytes: wrap,
          })),
          [],
        );
      });
    } catch (error) {
      return { failed: error instanceof Error ? error.message : String(error) };
    }
    return {
      read: store.counted.read - before.read,
      ranges: store.counted.ranges - before.ranges,
    };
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

const HELD = Lookup.held();
const rows: { log: string; small: Looked; big: Looked; past: Looked }[] = [];
for (const [log, look, past] of [
  ["account", Lookup.account, PAST],
  ["audience", Lookup.audience, PAST],
  ["staged", Lookup.staged, PAST],
  ["paged", (competitors: number) => Lookup.paged(competitors), PAST],
  // A standing holds at most HELD staged `Remove`s (Lookup.capped).
  ["seated", Lookup.seated, HELD],
] as const)
  rows.push({ log, small: await look(SMALL), big: await look(10 * SMALL), past: await look(past) });
const seat = await Lookup.seat();
const capped = await Lookup.capped(HELD);
const below = await Lookup.capped(HELD - 1);
const pruned = await Lookup.pruned();
const rounds = { small: await Lookup.rounds(SMALL / 10), big: await Lookup.rounds(SMALL) };
/** What `runs` full-width losing runs add to a page of `members` wraps, over the page alone. */
const decided = async (members: number): Promise<Looked> => {
  const [alone, beside] = [
    await Lookup.positions(members, 0),
    await Lookup.positions(members, RUNS),
  ];
  return "read" in alone && "read" in beside
    ? { read: beside.read - alone.read, ranges: beside.ranges - alone.ranges }
    : "failed" in beside
      ? beside
      : alone;
};
const positions = { small: await decided(SMALL), big: await decided(10 * SMALL) };
const positionsGrowth =
  "read" in positions.small && "read" in positions.big
    ? Math.max(
        Math.max(positions.big.read, 1) / Math.max(positions.small.read, 1),
        Math.max(positions.big.ranges, 1) / Math.max(positions.small.ranges, 1),
      )
    : Infinity;
const share = await Lookup.share();
const removes = await Lookup.removes(ROWS.wrap);
const departed = await Lookup.departed();
const inline = await Lookup.inline(PAGE - 1);
const succeeded = await Lookup.succeeded(PAGE - 1);
/** A root naming as many members as Convex's index ranges a call reads: each `Add` reads at least
 * its member's standing, so only a push whose pages leave the replay's transaction lands it,
 * however few ranges a member costs (docs/spec/sync/keys.yaml, Borne, Paged). */
const borne = await Lookup.borne(LIMITS.indexRanges);
/** A successor's page of `Add`s and its first `Key`'s call, each as full as {@link OWN} cuts it,
 * every member re-added past the prefix, the costliest row each holds
 * (docs/spec/sync/keys.yaml, Succeeded, Paged). */
const page = await Lookup.succeeded(ROWS.add, ROWS.add, false);
const pairs = Math.floor((ROWS.key - 2) / 2);
const keyed = await Lookup.succeeded(pairs, pairs);
/** Whether `ranges` over `rows` rows of a call of `kind` stays within its stated own reads and four
 * a row, and so within Convex's index ranges (docs/spec/sync/keys.yaml, Paged). */
const stated = (kind: Call, rows: number, ranges: number): boolean =>
  rows <= ROWS[kind] && ranges <= OWN[kind] + ROW * rows && ranges <= LIMITS.indexRanges;
/** E4's count of the inline variant's old-log readers past its prefix (docs/spec/sync/keys.yaml,
 * Succeeded). */
const READDED = 200;
const readded = await Lookup.succeeded(PAGE - 1, READDED);
const growth = (row: (typeof rows)[number]): number =>
  "read" in row.small && "read" in row.big
    ? Math.max(row.big.read / row.small.read, row.big.ranges / row.small.ranges)
    : Infinity;
const worst = Math.max(...rows.map(growth));
const wrapped = await Lookup.wrapped();
/** A staged wrap's reads where a joined run stands above its member's newest entry: that run's
 * entry of the member, the member's newest entry below the run and the wrap already filed, three
 * index ranges and at most two documents, and the staging's own reads (docs/spec/sync/keys.yaml,
 * Paged, Staged). */
const WRAPPED = { ranges: 3 * PAGE + 8, read: 2 * PAGE + 8 };
/** A staged `Remove`'s documents: its member's standing, read once, and the wrap already filed,
 * and the staging's own; its index ranges are its kind's (docs/spec/sync/keys.yaml, Paged,
 * Staged). */
const REMOVES = { read: 2 * ROWS.wrap + 8 };
/** A `Key`'s call's reads: each `Remove` its member's standing, read once, the start its staged
 * runs share and the stagings that wrap it, three index ranges and two documents, and the call's
 * own: its caller's seat, signer and anchor, its log's root, its staging and its wrap
 * (docs/spec/sync/keys.yaml, Paged, Staged). */
const INLINE = { ranges: 3 * PAGE + 16, read: 2 * PAGE + 8 };
/** A successor's first `Key`'s call's reads: each `Add` its member's standing in the log it
 * succeeds, read once for the prefix check and the count, its standing here and its wrap, three
 * index ranges and two documents, and the call's own, {@link INLINE}'s with the prefix's root,
 * `Succeeds` entry and the keyring it succeeds (docs/spec/sync/keys.yaml, Succeeded, Paged). */
const SUCCEEDED = { ranges: 3 * PAGE + 24, read: 2 * PAGE + 24 };
/** {@link SUCCEEDED} where the old log appended each member's `Remove` past the prefix: each
 * `Add` adds its seat at the prefix, its newest appended entry below it and the joined `Remove`
 * between, two index ranges and at most two documents, read once a call
 * (docs/spec/sync/keys.yaml, Succeeded, Paged). */
const READDED_BOUND = { ranges: 5 * PAGE + 24, read: 4 * PAGE + 24 };
const pass =
  worst <= 2 &&
  "ranges" in wrapped &&
  wrapped.ranges <= WRAPPED.ranges &&
  wrapped.read <= WRAPPED.read &&
  "read" in seat &&
  seat.read === 1 &&
  HELD > 0 &&
  capped === `limitExceeded: ${HELD} held, 0 staged` &&
  below === `staged: ${HELD} held, 1 staged` &&
  pruned === "0 held, 0 staged" &&
  rounds.small === "1 held, 1 staged" &&
  rounds.big === "1 held, 1 staged" &&
  positionsGrowth <= 2 &&
  "ranges" in share &&
  share.ranges <= WRAPPED.ranges &&
  departed === "none,1,2,1" &&
  "ranges" in inline &&
  inline.ranges <= INLINE.ranges &&
  inline.read <= INLINE.read &&
  "ranges" in succeeded &&
  succeeded.ranges <= SUCCEEDED.ranges &&
  succeeded.read <= SUCCEEDED.read &&
  "ranges" in readded &&
  readded.ranges <= READDED_BOUND.ranges &&
  readded.read <= READDED_BOUND.read &&
  "ranges" in removes &&
  "queries" in removes &&
  stated("wrap", ROWS.wrap, removes.queries) &&
  stated("wrap", ROWS.wrap, removes.ranges) &&
  removes.read <= REMOVES.read &&
  "spent" in borne &&
  borne.spent.every(({ kind, rows, ranges }) => stated(kind, rows, ranges)) &&
  "queries" in page &&
  stated("add", ROWS.add, page.queries) &&
  "queries" in keyed &&
  stated("key", 2 * pairs + 2, keyed.queries) &&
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
    wrapped,
    seat,
    held: HELD,
    capped,
    below,
    pruned,
    rounds,
    positions: { ...positions, growth: positionsGrowth },
    share,
    removes,
    departed,
    inline,
    succeeded,
    readded,
    borne,
    page,
    keyed,
  })}\n`,
);
process.exitCode = pass ? 0 : 1;
