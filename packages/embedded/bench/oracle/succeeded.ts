/**
 * `succeeded`: the deployment's admission of a successor root ({@link Succeeded}) through the
 * component's own `keyrings:append`, its entries signed by real Ed25519 device keys. A row's newest
 * keyed root itself succeeds an older one, so a successor states two successions; its log holds
 * two `Key`s past an `Add`. A successor stating the log's length and tip, or a prefix the log holds
 * as a device that split at its verified tip does, with the successions and generations that log
 * gives, is admitted; one stating another length, a tip the log does not hold there, other
 * generations or other successions is refused and writes nothing. On a successor rooted at a
 * shorter prefix, a re-append of the old log's `Add` past it is admitted once ({@link Reappended});
 * one inside the stated prefix, naming another entry's digest, carrying the `Add` as a `Remove`, or
 * re-appending the same entry again is refused and writes nothing.
 *
 * `derived` (review 4, A4-6): a successor's first `Key` lands only naming its creator and every
 * account member at its prefix but those a device of which signed past it.
 *
 * `reskip` (review 4, B4-4): on a successor rooted before the old log's `Remove` of a member it
 * adds, a re-append past that `Remove` is refused; the `Remove` is admitted, and then one past a
 * `Remove` of an account the successor does not name. A cursor that skipped would admit the first
 * and then refuse the `Remove` as out of place, the removed member kept.
 */
import { ConvexError, v } from "convex/values";

import { internalMutation } from "../../src/component/server";
import { Hasher, Hex } from "../../src/lib/digest";
import { Domain } from "../../src/lib/domain";
import type { Anchor, Op } from "../../src/lib/sealed";
import { Signer } from "../signer";
import { wrapping } from "../ring";
import { Registry } from "./registry";
import { Versions } from "./store";
import type { Borne, Reappended, Succeeded } from "../../../../docs/spec/sync/keys.yaml";

const PRINCIPAL = "principal";
const TABLE = "teams";
const ROW = "r1";
/** The account log's tip, which every audience entry anchors at. */
const ANCHOR: Anchor = { length: 1, tip: new Uint8Array(32).fill(0xdd) };
const OLDER = new Uint8Array(32).fill(0x0e);
/** What the older root's successor states it held: its successions and generations. */
const STATED = { successions: 1, generations: 3 };

/** The caller's account log seating `devices`, and the row's newest keyed root and its log. */
const seed = internalMutation({
  args: {
    account: v.string(),
    devices: v.array(v.string()),
    others: v.optional(v.array(v.object({ account: v.string(), device: v.string() }))),
    members: v.optional(v.number()),
    root: v.string(),
    entries: v.array(
      v.object({
        bytes: v.bytes(),
        member: v.optional(v.string()),
        removed: v.optional(v.literal(true)),
        key: v.optional(v.string()),
      }),
    ),
  },
  returns: v.null(),
  handler: async (ctx, { account, devices, others, members, root, entries }) => {
    const log = await ctx.db.insert("keyrings", {
      root: account,
      user: PRINCIPAL,
      head: Hex.encode(ANCHOR.tip),
      length: ANCHOR.length,
      generations: 0,
      status: { kind: "staged" },
    });
    for (const device of devices)
      await ctx.db.insert("seats", { keyring: log, member: device, joined: true });
    for (const [at, other] of (others ?? []).entries()) {
      const held = await ctx.db.insert("keyrings", {
        root: other.account,
        user: `other${at}`,
        head: Hex.encode(ANCHOR.tip),
        length: ANCHOR.length,
        generations: 0,
        status: { kind: "staged" },
      });
      await ctx.db.insert("seats", { keyring: held, member: other.device, joined: true });
    }
    await ctx.db.insert("keyrings", {
      root: Hex.encode(OLDER),
      table: TABLE,
      row: ROW,
      head: "",
      length: 0,
      generations: 0,
      status: { kind: "succeeded", key: "older", successor: root },
    });
    let generations = 0;
    let key: string | undefined;
    const audience = await ctx.db.insert("keyrings", {
      root,
      table: TABLE,
      row: ROW,
      head: "",
      length: 0,
      generations: 0,
      succeeds: Hex.encode(OLDER),
      members: members ?? 2,
      status: { kind: "staged" },
    });
    for (const [at, entry] of entries.entries()) {
      if (entry.key !== undefined) generations += 1;
      key = entry.key ?? key;
      await ctx.db.insert("entries", { keyring: audience, at, generations, ...entry });
    }
    const last = entries.at(-1);
    await ctx.db.patch("keyrings", audience, {
      head: last === undefined ? "" : Successors.digest(last.bytes),
      length: entries.length,
      generations,
      ...(key === undefined ? {} : { status: { kind: "keyed", key } }),
    });
    return null;
  },
});

export class Successors {
  readonly #registry: Registry;
  readonly lines: string[] = [];
  #held = true;

  constructor() {
    this.#registry = new Registry(new Versions());
    this.#registry.add("succeeded:seed", seed);
  }

  static digest(this: void, bytes: ArrayBuffer | Uint8Array): string {
    return Hex.encode(new Hasher(Domain.SEAL_ENTRY).fixed(new Uint8Array(bytes)).finish());
  }

  /** A successor root of the row, signed by `signer`, its `Succeeds` stating `succeeds`. */
  async #append(
    signer: Signer,
    account: Uint8Array,
    succeeds: Extract<Op, { op: "succeeds" }>,
  ): Promise<string> {
    const root = await signer.entry(
      new Uint8Array(32),
      {
        op: "root",
        name: { kind: "audience", table: TABLE, row: ROW },
        member: { kind: "account", key: account },
      },
      ANCHOR,
    );
    const second = await signer.entry(
      Hex.decode(Successors.digest(root)) ?? new Uint8Array(32),
      succeeds,
      ANCHOR,
    );
    try {
      const head: unknown = await this.#registry.mutation("keyrings:append", {
        principal: PRINCIPAL,
        entries: [root.buffer, second.buffer],
        wraps: [],
        senders: [],
      });
      const rooted = String(Reflect.get(Object(head), "root"));
      return rooted === Successors.digest(root) ? "admitted" : `answered ${rooted}`;
    } catch (error) {
      if (!(error instanceof ConvexError)) throw error;
      const data: unknown = error.data;
      return `refused ${String(Reflect.get(Object(data), "message"))}`;
    }
  }

  /** One entry `signer` appends to the successor `root` at `prev`, re-appending what `from` names. */
  async #reappend(
    signer: Signer,
    root: string,
    prev: Uint8Array,
    op: Op,
    from: Anchor,
  ): Promise<string> {
    const entry = await signer.entry(prev, op, ANCHOR, from);
    try {
      const head: unknown = await this.#registry.mutation("keyrings:append", {
        principal: PRINCIPAL,
        root,
        entries: [entry.buffer],
        wraps: [],
        senders: [],
      });
      const moved = String(Reflect.get(Object(head), "head"));
      return moved === Successors.digest(entry) ? "admitted" : `answered ${moved}`;
    } catch (error) {
      if (!(error instanceof ConvexError)) throw error;
      const data: unknown = error.data;
      return `refused ${String(Reflect.get(Object(data), "message"))}`;
    }
  }

  #expect(step: string, seen: string, admitted: boolean): void {
    const held = admitted ? seen === "admitted" : seen.startsWith("refused ");
    this.#held &&= held;
    this.lines.push(
      `succeeded ${step}: ${seen}${held ? "" : `, wanted ${admitted ? "admitted" : "refused"}`}`,
    );
  }

  async check(): Promise<boolean> {
    const account = new Uint8Array(32).fill(0xa1);
    const other = new Uint8Array(32).fill(0xb2);
    const cases = [
      { step: "the log's length and tip", admitted: true, length: 5, at: 4, generations: 5 },
      { step: "a prefix the log holds", admitted: true, length: 4, at: 3, generations: 4 },
      { step: "generations one past", admitted: false, length: 5, at: 4, generations: 6 },
      { step: "the prefix's generations short", admitted: false, length: 4, at: 3, generations: 3 },
      { step: "a length past the log", admitted: false, length: 6, at: 4, generations: 5 },
      { step: "a length of none", admitted: false, length: 0, at: 4, generations: 3 },
      { step: "a tip another place holds", admitted: false, length: 5, at: 3, generations: 5 },
      {
        step: "successions one past",
        admitted: false,
        length: 5,
        at: 4,
        generations: 5,
        successions: STATED.successions + 2,
      },
    ];
    const signers = await Promise.all(cases.map(() => Signer.open()));
    const prefix = await Signer.open();
    const writer = await Signer.open();
    const key = (fill: number): Op => ({
      op: "key",
      id: new Uint8Array(16).fill(fill),
      recipient: { suite: 2, key: new Uint8Array(1216).fill(fill) },
      members: new Uint8Array(32).fill(fill),
    });
    const ops: Array<{ op: Op; member?: string; key?: string }> = [
      {
        op: {
          op: "root",
          name: { kind: "audience", table: TABLE, row: ROW },
          member: { kind: "account", key: account },
        },
        member: Hex.encode(account),
      },
      { op: { op: "succeeds", root: OLDER, length: 2, tip: OLDER, ...STATED } },
      { op: key(1), key: "01".repeat(16) },
      {
        op: { op: "add", member: { kind: "account", key: other }, via: [] },
        member: Hex.encode(other),
      },
      { op: key(2), key: "02".repeat(16) },
    ];
    const entries: Array<{ bytes: ArrayBuffer; member?: string; key?: string }> = [];
    let prev: Uint8Array = new Uint8Array(32);
    for (const { op, ...named } of ops) {
      const bytes = await writer.entry(prev, op, ANCHOR);
      entries.push({ bytes: bytes.buffer, ...named });
      prev = Hex.decode(Successors.digest(bytes)) ?? new Uint8Array(32);
    }
    const root = Successors.digest(entries[0]?.bytes ?? new ArrayBuffer(0));
    const tips = entries.map(
      ({ bytes }) => Hex.decode(Successors.digest(bytes)) ?? new Uint8Array(32),
    );
    await this.#registry.mutation("succeeded:seed", {
      account: Hex.encode(account),
      devices: [...signers, prefix].map((signer) => Hex.encode(signer.key)),
      root,
      entries,
    });
    for (const [at, each] of cases.entries()) {
      const signer = signers[at];
      if (signer === undefined) continue;
      const seen = await this.#append(signer, account, {
        op: "succeeds",
        root: Hex.decode(root) ?? new Uint8Array(32),
        length: each.length,
        tip: tips[each.at] ?? new Uint8Array(32),
        successions: each.successions ?? STATED.successions + 1,
        generations: each.generations,
      });
      this.#expect(each.step, seen, each.admitted);
    }
    // {@link Reappended}: a successor at the prefix of 3, before the old log's `Add` at 3.
    const rooted = await prefix.entry(
      new Uint8Array(32),
      {
        op: "root",
        name: { kind: "audience", table: TABLE, row: ROW },
        member: { kind: "account", key: account },
      },
      ANCHOR,
    );
    const stated = await prefix.entry(
      Hex.decode(Successors.digest(rooted)) ?? new Uint8Array(32),
      {
        op: "succeeds",
        root: Hex.decode(root) ?? new Uint8Array(32),
        length: 3,
        tip: tips[2] ?? new Uint8Array(32),
        successions: STATED.successions + 1,
        generations: STATED.generations + 1,
      },
      ANCHOR,
    );
    await this.#registry.mutation("keyrings:append", {
      principal: PRINCIPAL,
      entries: [rooted.buffer, stated.buffer],
      wraps: [],
      senders: [],
    });
    const successor = Successors.digest(rooted);
    const head = Hex.decode(Successors.digest(stated)) ?? new Uint8Array(32);
    const added: Op = { op: "add", member: { kind: "account", key: other }, via: [] };
    const at = (length: number): Anchor => ({
      length,
      tip: tips[length - 1] ?? new Uint8Array(32),
    });
    const reappends: Array<{ step: string; op: Op; from: Anchor; admitted: boolean }> = [
      { step: "a re-append inside the stated prefix", op: key(9), from: at(3), admitted: false },
      {
        step: "a re-append naming another entry's digest",
        op: added,
        from: { length: 4, tip: tips[4] ?? new Uint8Array(32) },
        admitted: false,
      },
      {
        step: "an `Add` re-appended as a `Remove`",
        op: { op: "remove", member: { kind: "account", key: other } },
        from: at(4),
        admitted: false,
      },
      { step: "the held `Add` re-appended", op: added, from: at(4), admitted: true },
    ];
    let tail = head;
    for (const each of reappends) {
      const seen = await this.#reappend(prefix, successor, tail, each.op, each.from);
      this.#expect(each.step, seen, each.admitted);
      if (seen === "admitted")
        tail =
          Hex.decode(Successors.digest(await prefix.entry(tail, each.op, ANCHOR, each.from))) ??
          tail;
    }
    const again = await this.#reappend(prefix, successor, tail, key(9), at(4));
    this.#expect("the same entry re-appended again", again, false);
    this.lines.push(`succeeded: ${this.#held ? "held" : "RED"}`);
    return this.#held;
  }

  /**
   * `derived` (review 4, A4-6): a keyed successor at the prefix of 6, where the old log names
   * `account`, `other` and `third` and a device of `third` signed the `Add` of `fourth` past it,
   * adding the accounts `left` leaves: admitted adding both, or leaving out `third`, a signer past
   * the prefix; refused leaving out `other`, or adding `fourth`, no member there.
   */
  /**
   * `squatted` ({@link Borne}): a signed-in user's keyless root of a row no root names, appended
   * through the public `keyrings:append` rather than carried by the push inserting the row, is
   * refused and writes nothing, so no one makes a row keyless by signing in.
   */
  async squatted(): Promise<boolean> {
    const account = new Uint8Array(32).fill(0xa1);
    const device = await Signer.open();
    await this.#registry.mutation("succeeded:seed", {
      account: Hex.encode(account),
      devices: [Hex.encode(device.key)],
      root: "00".repeat(32),
      entries: [],
    });
    const root = await device.entry(
      new Uint8Array(32),
      {
        op: "root",
        name: { kind: "row", table: TABLE, row: "squatted", keyed: false },
        member: { kind: "account", key: account },
      },
      ANCHOR,
    );
    let seen: string;
    try {
      const head: unknown = await this.#registry.mutation("keyrings:append", {
        principal: PRINCIPAL,
        entries: [root.buffer],
        wraps: [],
        senders: [],
      });
      const rooted = String(Reflect.get(Object(head), "root"));
      seen = rooted === Successors.digest(root) ? "admitted" : `answered ${rooted}`;
    } catch (error) {
      if (!(error instanceof ConvexError)) throw error;
      seen = `refused ${String(Reflect.get(Object(error.data), "message"))}`;
    }
    this.#expect("a keyless root no push carries", seen, false);
    return this.#held;
  }

  async derived(left: "none" | "other" | "third" | "stranger"): Promise<boolean> {
    const account = new Uint8Array(32).fill(0xa1);
    const other = new Uint8Array(32).fill(0xb2);
    const third = new Uint8Array(32).fill(0xc3);
    const fourth = new Uint8Array(32).fill(0xd4);
    const prefix = await Signer.open();
    const writer = await Signer.open();
    const thirds = await Signer.open();
    const key = (fill: number): Op => ({
      op: "key",
      id: new Uint8Array(16).fill(fill),
      recipient: { suite: 2, key: new Uint8Array(1216).fill(fill) },
      members: new Uint8Array(32).fill(fill),
    });
    const member = (key: Uint8Array) => ({ kind: "account" as const, key });
    const add = (key: Uint8Array): Op => ({ op: "add", member: member(key), via: [] });
    const rootOp: Op = {
      op: "root",
      name: { kind: "audience", table: TABLE, row: ROW },
      member: member(account),
    };
    const ops: Array<{ op: Op; signer: Signer; member?: string; key?: string }> = [
      { op: rootOp, signer: writer, member: Hex.encode(account) },
      { op: { op: "succeeds", root: OLDER, length: 2, tip: OLDER, ...STATED }, signer: writer },
      { op: key(1), signer: writer, key: "01".repeat(16) },
      { op: add(other), signer: writer, member: Hex.encode(other) },
      { op: add(third), signer: writer, member: Hex.encode(third) },
      { op: key(2), signer: writer, key: "02".repeat(16) },
      { op: add(fourth), signer: thirds, member: Hex.encode(fourth) },
    ];
    const entries: Array<{ bytes: ArrayBuffer; member?: string; key?: string }> = [];
    let prev: Uint8Array = new Uint8Array(32);
    for (const { op, signer, ...named } of ops) {
      const bytes = await signer.entry(prev, op, ANCHOR);
      entries.push({ bytes: bytes.buffer, ...named });
      prev = Hex.decode(Successors.digest(bytes)) ?? new Uint8Array(32);
    }
    const root = Successors.digest(entries[0]?.bytes ?? new ArrayBuffer(0));
    const tips = entries.map(
      ({ bytes }) => Hex.decode(Successors.digest(bytes)) ?? new Uint8Array(32),
    );
    await this.#registry.mutation("succeeded:seed", {
      account: Hex.encode(account),
      devices: [Hex.encode(prefix.key)],
      others: [{ account: Hex.encode(third), device: Hex.encode(thirds.key) }],
      members: 4,
      root,
      entries,
    });
    const added = {
      none: [other, third],
      other: [third],
      third: [other],
      stranger: [other, third, fourth],
    }[left];
    const generation = key(0x70);
    const successor: Op[] = [
      rootOp,
      {
        op: "succeeds",
        root: Hex.decode(root) ?? new Uint8Array(32),
        length: 6,
        tip: tips[5] ?? new Uint8Array(32),
        successions: STATED.successions + 1,
        generations: STATED.generations + 2,
      },
      ...added.map(add),
      generation,
    ];
    const signed: Uint8Array[] = [];
    let tail: Uint8Array = new Uint8Array(32);
    for (const op of successor) {
      const bytes = await prefix.entry(tail, op, ANCHOR);
      signed.push(bytes);
      tail = Hex.decode(Successors.digest(bytes)) ?? new Uint8Array(32);
    }
    const wraps = [account, ...added].map((each) => ({
      key: "70".repeat(16),
      kind: "account" as const,
      member: Hex.encode(each),
      recipient: new Uint8Array(32).fill(7).buffer,
      bytes: wrapping(),
    }));
    let seen: string;
    try {
      const head: unknown = await this.#registry.mutation("keyrings:append", {
        principal: PRINCIPAL,
        entries: signed.map((bytes) => bytes.buffer),
        wraps,
        senders: [],
      });
      const rooted = String(Reflect.get(Object(head), "root"));
      seen =
        rooted === Successors.digest(signed[0] ?? new Uint8Array(0))
          ? "admitted"
          : `answered ${rooted}`;
    } catch (error) {
      if (!(error instanceof ConvexError)) throw error;
      const data: unknown = error.data;
      seen = `refused ${String(Reflect.get(Object(data), "message"))}`;
    }
    const step = {
      none: "a keyed successor adding every member at its prefix",
      other: "a keyed successor leaving out a member that signed nothing past its prefix",
      third: "a keyed successor leaving out a member a device of which signed past its prefix",
      stranger: "a keyed successor adding an account no member at its prefix",
    }[left];
    this.#expect(`derived: ${step}`, seen, left === "none" || left === "third");
    return this.#held;
  }

  /** `reskip`: re-appends on a successor rooted before a `Remove` of a member it adds. */
  async skipped(): Promise<boolean> {
    const account = new Uint8Array(32).fill(0xa1);
    const other = new Uint8Array(32).fill(0xb2);
    const third = new Uint8Array(32).fill(0xc3);
    const fourth = new Uint8Array(32).fill(0xd4);
    const prefix = await Signer.open();
    const writer = await Signer.open();
    const key = (fill: number): Op => ({
      op: "key",
      id: new Uint8Array(16).fill(fill),
      recipient: { suite: 2, key: new Uint8Array(1216).fill(fill) },
      members: new Uint8Array(32).fill(fill),
    });
    const member = (key: Uint8Array) => ({ kind: "account" as const, key });
    const add = (key: Uint8Array): Op => ({ op: "add", member: member(key), via: [] });
    const remove = (key: Uint8Array): Op => ({ op: "remove", member: member(key) });
    // The old log: root, succeeds, Key, Add other, Key, then past the prefix of 5: Remove other,
    // Add third, Remove third, Add fourth.
    const ops: Array<{ op: Op; member?: string; removed?: true; key?: string }> = [
      {
        op: {
          op: "root",
          name: { kind: "audience", table: TABLE, row: ROW },
          member: member(account),
        },
        member: Hex.encode(account),
      },
      { op: { op: "succeeds", root: OLDER, length: 2, tip: OLDER, ...STATED } },
      { op: key(1), key: "01".repeat(16) },
      { op: add(other), member: Hex.encode(other) },
      { op: key(2), key: "02".repeat(16) },
      { op: remove(other), member: Hex.encode(other), removed: true },
      { op: add(third), member: Hex.encode(third) },
      { op: remove(third), member: Hex.encode(third), removed: true },
      { op: add(fourth), member: Hex.encode(fourth) },
    ];
    const entries: Array<{ bytes: ArrayBuffer; member?: string; removed?: true; key?: string }> =
      [];
    let prev: Uint8Array = new Uint8Array(32);
    for (const { op, ...named } of ops) {
      const bytes = await writer.entry(prev, op, ANCHOR);
      entries.push({ bytes: bytes.buffer, ...named });
      prev = Hex.decode(Successors.digest(bytes)) ?? new Uint8Array(32);
    }
    const root = Successors.digest(entries[0]?.bytes ?? new ArrayBuffer(0));
    const tips = entries.map(
      ({ bytes }) => Hex.decode(Successors.digest(bytes)) ?? new Uint8Array(32),
    );
    await this.#registry.mutation("succeeded:seed", {
      account: Hex.encode(account),
      devices: [Hex.encode(prefix.key)],
      root,
      entries,
    });
    const rooted = await prefix.entry(
      new Uint8Array(32),
      { op: "root", name: { kind: "audience", table: TABLE, row: ROW }, member: member(account) },
      ANCHOR,
    );
    const stated = await prefix.entry(
      Hex.decode(Successors.digest(rooted)) ?? new Uint8Array(32),
      {
        op: "succeeds",
        root: Hex.decode(root) ?? new Uint8Array(32),
        length: 5,
        tip: tips[4] ?? new Uint8Array(32),
        successions: STATED.successions + 1,
        generations: STATED.generations + 2,
      },
      ANCHOR,
    );
    const added = await prefix.entry(
      Hex.decode(Successors.digest(stated)) ?? new Uint8Array(32),
      add(other),
      ANCHOR,
    );
    let seen = "admitted";
    try {
      await this.#registry.mutation("keyrings:append", {
        principal: PRINCIPAL,
        entries: [rooted.buffer, stated.buffer, added.buffer],
        wraps: [],
        senders: [],
      });
    } catch (error) {
      if (!(error instanceof ConvexError)) throw error;
      const data: unknown = error.data;
      seen = `refused ${String(Reflect.get(Object(data), "message"))}`;
    }
    this.#expect("reskip: a successor at the prefix of 5 adding `other`", seen, true);
    const successor = Successors.digest(rooted);
    let tail = Hex.decode(Successors.digest(added)) ?? new Uint8Array(32);
    const at = (length: number): Anchor => ({
      length,
      tip: tips[length - 1] ?? new Uint8Array(32),
    });
    const steps: Array<{ step: string; op: Op; from: Anchor; admitted: boolean }> = [
      {
        step: "reskip: the `Add` at 7, past the `Remove` of `other` at 6, which it names",
        op: add(third),
        from: at(7),
        admitted: false,
      },
      {
        step: "reskip: the `Remove` of `other` at 6",
        op: remove(other),
        from: at(6),
        admitted: true,
      },
      {
        step: "reskip: the `Add` at 9, past the `Remove` at 8 of an account it does not name",
        op: add(fourth),
        from: at(9),
        admitted: true,
      },
      {
        step: "reskip: the `Remove` at 8, behind the newest re-append",
        op: remove(third),
        from: at(8),
        admitted: false,
      },
    ];
    for (const each of steps) {
      const reappended = await this.#reappend(prefix, successor, tail, each.op, each.from);
      this.#expect(each.step, reappended, each.admitted);
      if (reappended === "admitted")
        tail =
          Hex.decode(Successors.digest(await prefix.entry(tail, each.op, ANCHOR, each.from))) ??
          tail;
    }
    this.lines.push(`reskip: ${this.#held ? "held" : "RED"}`);
    return this.#held;
  }
}
