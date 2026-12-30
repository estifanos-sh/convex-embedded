/** {@link Paged} */
import encoded from "../../dist/wasm/seal.js";
import { unbase64 } from "../lib/base64";
import { Hex } from "../lib/digest";
import { EmbeddedInvariantError, hostedError, unsuited } from "../lib/error";
import { Reader } from "../lib/reader";
import { Writer as Bytes } from "../lib/writer";
import type { Doc, Id, MutationCtx, QueryCtx } from "./server";
import type { Op } from "../lib/sealed";
import { stored } from "./chunked/store";
import { type Claimed, type Noded, Staged } from "./staged";
import type { Anchored, Paged } from "../../../../docs/spec/sync/keys.yaml";

const CALL = { judge: 0, stands: 1, live: 2, account: 3 } as const;
const ASKS = 0;
const REFUSED = 5;
/** {@link Anchored} */
const UNSETTLED = 6;
/** docs/spec/sync/keys.yaml, Staged */
const TAGS = { account: 0, device: 0, link: 0, recovery: 0, mark: 1, left: 2, node: 3 } as const;
/** {@link Anchored} */
const OPEN = (1n << 64n) - 1n;
/** {@link Anchored} */
const NOW = [undefined, "member", "dropped", "gone"] as const;

/** {@link Anchored} */
export interface Stood {
  readonly now: "member" | "dropped" | "gone";
  readonly sealer: boolean;
  readonly left: number | undefined;
}

/** {@link Paged} */
export interface Logged {
  readonly account: string;
  readonly member: string | undefined;
  readonly name: string | undefined;
  readonly fold: ArrayBuffer;
}

/** docs/spec/sync/keys.yaml, Staged */
export interface Stager {
  readonly device: string;
  readonly account: string;
}

/** docs/spec/sync/keys.yaml, Invited */
export interface Mint {
  readonly invite: string;
  readonly row: Pick<Doc<"invites">, "key" | "token" | "escrow">;
}

/** {@link Paged} */
type Put =
  | { readonly kind: "member"; readonly member: string; readonly fold: ArrayBuffer }
  | {
      readonly kind: "node";
      readonly row: Pick<Doc<"nodes">, "at" | "account" | "device" | "rests" | "fold">;
    }
  | { readonly kind: "invite"; readonly invite: string; readonly fold: ArrayBuffer }
  | {
      readonly kind: "stage";
      readonly key: string;
      readonly keyed: boolean;
      readonly fold: ArrayBuffer;
    }
  | { readonly kind: "fall"; readonly row: Pick<Doc<"falls">, "account" | "place" | "fold"> };

/** {@link Paged} */
export type Judged =
  | {
      readonly kind: "ordered";
      readonly puts: readonly Put[];
      readonly logged: readonly Logged[];
    }
  | { readonly kind: "refused"; readonly error: Refusal };

/** {@link Paged} */
export class Audience {
  static #compiled: WebAssembly.Module | undefined;
  static #kept: WebAssembly.Instance | undefined;

  #head: ArrayBuffer | undefined;
  #until: number | undefined;
  readonly #accounts = new Map<string, Promise<Doc<"keyrings"> | null>>();
  readonly #entries = new Map<string, Promise<Doc<"entries"> | null>>();
  readonly #standings = new Map<string, Doc<"standings"> | null>();
  readonly #invites = new Map<string, Doc<"invites"> | null>();
  readonly #stagings = new Map<string, Doc<"stagings"> | null>();
  readonly #claims = new Map<string, Claimed | null>();

  constructor(
    private readonly ctx: QueryCtx,
    private readonly keyring: Doc<"keyrings">,
  ) {
    this.#head = keyring.fold;
  }

  get head(): ArrayBuffer | undefined {
    return this.#head;
  }

  /** {@link Anchored} */
  bounded(head: Doc<"keyrings">): Doc<"keyrings"> | undefined {
    return this.#until === undefined ? undefined : { ...head, length: this.#until };
  }

  /** {@link Anchored} */
  async judge(call: {
    readonly entries: readonly ArrayBuffer[];
    readonly staging: Uint8Array;
    readonly claims: ReadonlyArray<Claimed | Noded>;
  }): Promise<Judged> {
    const head = this.#head;
    const [tag, answer] = await this.#call((out) => {
      out.byte(CALL.judge);
      out.bool(head !== undefined);
      if (head !== undefined) out.raw(new Uint8Array(head));
      Audience.#list(out, call.entries, (entry) => out.bytes(new Uint8Array(entry)));
      out.raw(call.staging);
      Audience.#list(out, call.claims, (claim) => Audience.#claim(out, claim));
    });
    if (tag === REFUSED) return { kind: "refused", error: Audience.#refusal(answer) };
    this.#head = stored(answer.bytes());
    answer.u32();
    answer.u32();
    const puts: Put[] = [];
    const logged: Logged[] = [];
    answer.list(() => Audience.#put(answer, puts, logged));
    return { kind: "ordered", puts, logged };
  }

  async write(
    ctx: MutationCtx,
    puts: readonly Put[],
    beside: { readonly stager?: Stager | undefined; readonly minted?: Mint | undefined },
  ): Promise<void> {
    const keyring = this.keyring._id;
    for (const put of puts) {
      switch (put.kind) {
        case "member":
          await this.#member(ctx, put.member, put.fold);
          break;
        case "node": {
          const node = await this.#node(keyring, put.row.at);
          if (node === null) await ctx.db.insert("nodes", { keyring, ...put.row });
          else await ctx.db.patch("nodes", node._id, { fold: put.row.fold });
          break;
        }
        case "fall":
          await ctx.db.insert("falls", { keyring, ...put.row });
          break;
        case "invite": {
          const { invite, fold } = put;
          if (beside.minted?.invite === invite) {
            await ctx.db.insert("invites", {
              keyring,
              invite,
              ...beside.minted.row,
              state: "open",
              fold,
            });
            break;
          }
          const held = this.#invites.get(invite) ?? (await this.#invite(invite));
          if (held === null)
            throw new EmbeddedInvariantError(`an invite ${invite} no entry minted`);
          await ctx.db.patch("invites", held._id, { fold });
          break;
        }
        case "stage": {
          const state = put.keyed ? ("keyed" as const) : ("staged" as const);
          const read = this.#stagings.get(put.key);
          const held = read === undefined ? await this.#staging(put.key) : read;
          if (held !== null) await ctx.db.patch("stagings", held._id, { state, fold: put.fold });
          else if (beside.stager !== undefined)
            await ctx.db.insert("stagings", {
              keyring,
              key: put.key,
              ...beside.stager,
              state,
              fold: put.fold,
            });
          else throw new EmbeddedInvariantError(`a staging of ${put.key} no device made`);
          break;
        }
      }
    }
  }

  /** {@link Anchored} */
  moved(invite: string): void {
    this.#invites.delete(invite);
  }

  /** docs/spec/sync/keys.yaml, Staged */
  async file(ctx: MutationCtx, claim: Claimed): Promise<Claimed | null> {
    const at = `${claim.key}${claim.member}`;
    const read = this.#claims.get(at);
    const held =
      read === undefined
        ? await Staged.wrap(ctx.db, this.keyring._id, claim.key, claim.member)
        : read;
    if (held !== null) return held;
    await ctx.db.insert("wraps", { keyring: this.keyring._id, ...claim });
    this.#claims.set(at, claim);
    return null;
  }

  /** {@link Anchored} */
  async stands(member: string): Promise<Stood | undefined> {
    const head = this.#head;
    const account = Hex.decode(member);
    if (head === undefined || account?.length !== 32) return undefined;
    const [tag, answer] = await this.#call((out) => {
      out.byte(CALL.stands);
      out.raw(new Uint8Array(head));
      out.raw(account);
    });
    if (tag === REFUSED) throw Audience.#refusal(answer);
    if (tag === UNSETTLED) return this.#cut(answer);
    const now = NOW[answer.tag(4)];
    const sealer = answer.bool();
    answer.u32();
    if (answer.bool()) answer.take(32);
    const left = answer.bool() ? answer.u32() : undefined;
    return now === undefined ? undefined : { now, sealer, left };
  }

  /** docs/spec/sync/keys.yaml, Invited */
  async live(invite: string): Promise<boolean | undefined> {
    const head = this.#head;
    const entry = Hex.decode(invite);
    if (head === undefined || entry?.length !== 32) return false;
    const [tag, answer] = await this.#call((out) => {
      out.byte(CALL.live);
      out.raw(new Uint8Array(head));
      out.raw(entry);
    });
    if (tag === REFUSED) throw Audience.#refusal(answer);
    return tag === UNSETTLED ? this.#cut(answer) : answer.bool();
  }

  /** {@link Anchored} */
  async tenures(
    ctx: MutationCtx,
    { op }: { readonly op: Op },
    entry: ArrayBuffer,
    at: number,
  ): Promise<void> {
    const open = await this.#open(op);
    const answer = await this.#answered((out) => {
      out.byte(CALL.account);
      out.bytes(new Uint8Array(entry));
      out.u64(BigInt(at));
      Audience.#list(out, open, ({ device, from }) =>
        Audience.#tenure(out, device, from, undefined),
      );
    });
    for (const _ of Array.from({ length: answer.count() })) {
      const device = Hex.encode(answer.take(32));
      const from = Number(answer.u64());
      const until = answer.u64();
      const held = open.find((each) => each.device === device && each.from === from);
      if (until === OPEN)
        await ctx.db.insert("tenures", { account: this.keyring.root, device, from });
      else if (held !== undefined)
        await ctx.db.patch("tenures", held._id, { until: Number(until) });
    }
  }

  /** {@link Anchored} */
  async #open(op: Op): Promise<ReadonlyArray<Doc<"tenures">>> {
    const account = this.keyring.root;
    if (op.op === "reset")
      return await this.ctx.db
        .query("tenures")
        .withIndex("by_account_and_until", (q) => q.eq("account", account).eq("until", undefined))
        .collect();
    if (op.op !== "remove" || op.member.kind !== "device") return [];
    const device = Hex.encode(op.member.key);
    const newest = await this.ctx.db
      .query("tenures")
      .withIndex("by_account_and_device_and_from", (q) =>
        q.eq("account", account).eq("device", device),
      )
      .order("desc")
      .take(1);
    return newest.filter(({ until }) => until === undefined);
  }

  /** {@link Paged} */
  async #call(write: (out: Bytes) => void): Promise<readonly [tag: number, answer: Reader]> {
    const instance = Audience.#instance();
    let opening: ((out: Bytes) => void) | undefined = write;
    let lent: ReadonlyArray<{ readonly of: Uint8Array; readonly rows: readonly Uint8Array[] }> = [];
    for (;;) {
      const answer = new Reader(
        Audience.#served(
          instance,
          Bytes.encode((out) => {
            out.bool(opening !== undefined);
            opening?.(out);
            Audience.#list(out, lent, ({ of, rows }) => {
              out.raw(of);
              Audience.#list(out, rows, (row) => out.bytes(row));
            });
          }),
        ),
      );
      opening = undefined;
      const tag = answer.tag(7);
      if (tag !== ASKS) {
        Audience.#kept = instance;
        return [tag, answer];
      }
      const asks = answer.list(() => this.#ask(answer));
      lent = await Promise.all(asks.map(async (read) => await read()));
    }
  }

  /** {@link Anchored} */
  #cut(answer: Reader): undefined {
    answer.u32();
    this.#until = answer.u32();
  }

  async #answered(write: (out: Bytes) => void): Promise<Reader> {
    const [tag, answer] = await this.#call(write);
    if (tag === REFUSED) throw Audience.#refusal(answer);
    return answer;
  }

  /** {@link Paged} */
  #ask(answer: Reader): () => Promise<{ of: Uint8Array; rows: Uint8Array[] }> {
    const from = answer.offset;
    const { rest } = answer;
    const rows = this.#read(answer);
    const of = rest.slice(0, answer.offset - from);
    return async () => ({ of, rows: (await rows()).map((row) => new Uint8Array(row)) });
  }

  #read(of: Reader): () => Promise<ArrayBuffer[]> {
    const tag = of.tag(20);
    const hex = (length: number) => Hex.encode(of.take(length));
    const db = this.ctx.db;
    const keyring = this.keyring._id;
    const one = (row: ArrayBuffer | undefined) => (row === undefined ? [] : [row]);
    const marked = (row: unknown) => (row === null ? [] : [new Uint8Array([1]).buffer]);
    const within = async (
      log: Promise<Doc<"keyrings"> | null>,
      read: (held: Id<"keyrings">) => Promise<ArrayBuffer[]>,
    ) => {
      const held = await log;
      return held === null ? [] : await read(held._id);
    };
    const succeeded = (read: (old: Id<"keyrings">) => Promise<ArrayBuffer[]>) => () =>
      within(this.#succeeded(), read);
    switch (tag) {
      case 0: {
        const member = hex(32);
        return async () => one((await this.#standing(member))?.fold);
      }
      case 1: {
        const at = of.u32();
        return async () => one((await this.#node(keyring, at))?.fold);
      }
      case 2: {
        const account = hex(32);
        const device = hex(32);
        const rests = of.u32();
        return async () => {
          const newest = await db
            .query("nodes")
            .withIndex("by_keyring_and_signer", (q) =>
              q
                .eq("keyring", keyring)
                .eq("account", account)
                .eq("device", device)
                .eq("rests", rests),
            )
            .order("desc")
            .first();
          return one(newest?.fold);
        };
      }
      case 3: {
        const account = hex(32);
        return async () => {
          const node = await db
            .query("nodes")
            .withIndex("by_keyring_and_signer", (q) =>
              q.eq("keyring", keyring).eq("account", account),
            )
            .first();
          return one(node?.fold);
        };
      }
      case 4: {
        const invite = hex(32);
        return async () => one((await this.#invite(invite))?.fold);
      }
      case 5: {
        const key = hex(16);
        return async () =>
          marked(
            await db
              .query("entries")
              .withIndex("by_keyring_and_key", (q) => q.eq("keyring", keyring).eq("key", key))
              .first(),
          );
      }
      case 6: {
        const name = hex(32);
        return async () =>
          marked(
            await db
              .query("entries")
              .withIndex("by_keyring_and_name", (q) => q.eq("keyring", keyring).eq("name", name))
              .first(),
          );
      }
      case 7: {
        const account = hex(32);
        const length = of.u32();
        return () =>
          within(this.account(account), async (log) =>
            one((await this.#at(log, length - 1))?.bytes),
          );
      }
      case 8: {
        const account = hex(32);
        const device = hex(32);
        const length = of.u32();
        return async () => {
          const held = await db
            .query("tenures")
            .withIndex("by_account_and_device_and_from", (q) =>
              q.eq("account", account).eq("device", device).lt("from", length),
            )
            .order("desc")
            .take(1);
          return held.map((tenure) => Audience.#tenured(tenure));
        };
      }
      case 9: {
        const account = hex(32);
        const after = of.u32();
        const before = of.u32();
        return async () => {
          const closed = await db
            .query("tenures")
            .withIndex("by_account_and_until", (q) =>
              q.eq("account", account).gte("until", after).lt("until", before),
            )
            .take(1);
          return closed.map((tenure) => Audience.#tenured(tenure));
        };
      }
      case 10: {
        const account = hex(32);
        const length = of.u32();
        return () =>
          within(this.account(account), async (log) => one(await this.#recipient(log, length)));
      }
      case 11: {
        const length = of.u32();
        return succeeded(async (old) => one((await this.#at(old, length - 1))?.bytes));
      }
      case 12: {
        const after = of.u32();
        const before = of.u32();
        return succeeded(async (old) => {
          const removes = await db
            .query("entries")
            .withIndex("by_keyring_and_removed_and_at", (q) =>
              q
                .eq("keyring", old)
                .eq("removed", true)
                .gte("at", after)
                .lt("at", before - 1),
            )
            .collect();
          return removes.map(({ bytes }) => bytes);
        });
      }
      case 13: {
        const key = hex(16);
        return async () => one((await this.#staging(key))?.fold);
      }
      case 14: {
        const key = hex(16);
        const member = hex(32);
        return async () => {
          const row = await Staged.wrap(db, keyring, key, member);
          this.#claims.set(`${key}${member}`, row);
          if (row === null) return [];
          return [stored(Bytes.encode((out) => Audience.#claim(out, row)))];
        };
      }
      case 15: {
        const account = hex(32);
        const place = of.u32();
        return async () => one((await this.#fell(keyring, account, place))?.fold);
      }
      case 16: {
        const member = hex(32);
        const before = of.u32();
        return succeeded(async (old) => {
          const word = await db
            .query("entries")
            .withIndex("by_keyring_and_member_and_at", (q) =>
              q.eq("keyring", old).eq("member", member).lt("at", before),
            )
            .order("desc")
            .first();
          return one(word?.fold);
        });
      }
      case 17: {
        const account = hex(32);
        const from = of.u32();
        return succeeded(async (old) => {
          const past = await db
            .query("entries")
            .withIndex("by_keyring_and_account_and_at", (q) =>
              q.eq("keyring", old).eq("account", account).gte("at", from),
            )
            .first();
          return one(past?.bytes);
        });
      }
      case 18: {
        const at = of.u32();
        return succeeded(async (old) => one((await this.#node(old, at))?.fold));
      }
      default: {
        const length = of.u32();
        return succeeded(async (old) => one((await this.#at(old, length - 1))?.fold));
      }
    }
  }

  /** {@link Paged} */
  static async log(this: void, db: QueryCtx["db"], root: string): Promise<Doc<"keyrings"> | null> {
    return await db
      .query("keyrings")
      .withIndex("by_root", (q) => q.eq("root", root))
      .unique();
  }

  /** {@link Paged} */
  static async entry(
    this: void,
    db: QueryCtx["db"],
    keyring: Id<"keyrings">,
    at: number,
  ): Promise<Doc<"entries"> | null> {
    return await db
      .query("entries")
      .withIndex("by_keyring_and_at", (q) => q.eq("keyring", keyring).eq("at", at))
      .unique();
  }

  /** {@link Paged} */
  account(root: string): Promise<Doc<"keyrings"> | null> {
    const log = this.#accounts.get(root) ?? Audience.log(this.ctx.db, root);
    this.#accounts.set(root, log);
    return log;
  }

  /** {@link Paged} */
  #at(keyring: Id<"keyrings">, at: number): Promise<Doc<"entries"> | null> {
    const place = `${keyring} ${at}`;
    const entry = this.#entries.get(place) ?? Audience.entry(this.ctx.db, keyring, at);
    this.#entries.set(place, entry);
    return entry;
  }

  async #succeeded(): Promise<Doc<"keyrings"> | null> {
    const { succeeds } = this.keyring;
    return succeeds === undefined ? null : await this.account(succeeds);
  }

  /** docs/spec/sync/keys.yaml, Recipient */
  async #recipient(keyring: Id<"keyrings">, length: number): Promise<ArrayBuffer | undefined> {
    const tip = await this.#at(keyring, length - 1);
    if (tip === null || tip.generations === 0) return undefined;
    const keyed = await this.ctx.db
      .query("entries")
      .withIndex("by_keyring_and_generations", (q) =>
        q.eq("keyring", keyring).eq("generations", tip.generations),
      )
      .first();
    const name = Hex.decode(keyed?.name ?? "");
    return name?.length === 32 ? stored(name) : undefined;
  }

  async #standing(member: string): Promise<Doc<"standings"> | null> {
    const row = await this.ctx.db
      .query("standings")
      .withIndex("by_keyring_and_member", (q) =>
        q.eq("keyring", this.keyring._id).eq("member", member),
      )
      .unique();
    this.#standings.set(member, row);
    return row;
  }

  async #member(ctx: MutationCtx, member: string, fold: ArrayBuffer): Promise<void> {
    const read = this.#standings.get(member);
    const held = read === undefined ? await this.#standing(member) : read;
    if (held === null)
      await ctx.db.insert("standings", { keyring: this.keyring._id, member, fold });
    else await ctx.db.patch("standings", held._id, { fold });
  }

  #node(keyring: Id<"keyrings">, at: number): Promise<Doc<"nodes"> | null> {
    return this.ctx.db
      .query("nodes")
      .withIndex("by_keyring_and_at", (q) => q.eq("keyring", keyring).eq("at", at))
      .unique();
  }

  /** {@link Anchored} */
  #fell(keyring: Id<"keyrings">, account: string, place: number): Promise<Doc<"falls"> | null> {
    return this.ctx.db
      .query("falls")
      .withIndex("by_keyring_and_account_and_place", (q) =>
        q.eq("keyring", keyring).eq("account", account).gt("place", place),
      )
      .first();
  }

  async #invite(invite: string): Promise<Doc<"invites"> | null> {
    const row = await this.ctx.db
      .query("invites")
      .withIndex("by_keyring_and_invite", (q) =>
        q.eq("keyring", this.keyring._id).eq("invite", invite),
      )
      .unique();
    this.#invites.set(invite, row);
    return row;
  }

  async #staging(key: string): Promise<Doc<"stagings"> | null> {
    const row = await Staged.held(this.ctx.db, this.keyring._id, key);
    this.#stagings.set(key, row);
    return row;
  }

  static #put(this: void, answer: Reader, puts: Put[], logged: Logged[]): void {
    const hex = () => Hex.encode(answer.take(32));
    const optional = () => (answer.bool() ? hex() : undefined);
    switch (answer.tag(6)) {
      case 0: {
        const member = hex();
        puts.push({ kind: "member", member, fold: stored(answer.bytes()) });
        break;
      }
      case 1: {
        const at = answer.u32();
        const account = hex();
        const device = hex();
        const rests = answer.u32();
        const fold = stored(answer.bytes());
        puts.push({ kind: "node", row: { at, account, device, rests, fold } });
        break;
      }
      case 2: {
        const invite = hex();
        puts.push({ kind: "invite", invite, fold: stored(answer.bytes()) });
        break;
      }
      case 3: {
        const fold = stored(answer.bytes());
        const key = Hex.encode(answer.take(16));
        answer.u32();
        answer.u32();
        puts.push({ kind: "stage", key, keyed: answer.bool(), fold });
        break;
      }
      case 4: {
        const account = hex();
        const place = answer.u32();
        puts.push({ kind: "fall", row: { account, place, fold: stored(answer.bytes()) } });
        break;
      }
      default: {
        answer.u32();
        const account = hex();
        const member = optional();
        const name = optional();
        logged.push({ account, member, name, fold: stored(answer.bytes()) });
      }
    }
  }

  /** docs/spec/sync/keys.yaml, Staged */
  static #claim(this: void, out: Bytes, claim: Claimed | Noded): void {
    if ("node" in claim) {
      out.byte(TAGS.node);
      out.u32(claim.node);
      return;
    }
    const member = Hex.decode(claim.member);
    if (member?.length !== 32) throw refused("a claim's member is not 32 bytes");
    out.byte(TAGS[claim.kind]);
    out.raw(member);
    if ("recipient" in claim) out.raw(new Uint8Array(claim.recipient));
  }

  static #list<T>(this: void, out: Bytes, items: readonly T[], write: (item: T) => void): void {
    out.count(items.length);
    for (const item of items) write(item);
  }

  static #tenure(
    this: void,
    out: Bytes,
    device: string,
    from: number,
    until: number | undefined,
  ): void {
    const key = Hex.decode(device);
    if (key?.length !== 32) throw new EmbeddedInvariantError(`a tenure of device ${device}`);
    out.raw(key);
    out.u64(BigInt(from));
    out.u64(until === undefined ? OPEN : BigInt(until));
  }

  static #tenured(this: void, { device, from, until }: Doc<"tenures">): ArrayBuffer {
    return stored(Bytes.encode((out) => Audience.#tenure(out, device, from, until)));
  }

  static #refusal(this: void, answer: Reader): Refusal {
    switch (answer.tag(5)) {
      case 0: {
        const account = Hex.encode(answer.take(32));
        return refused(
          `an entry anchored where account ${account} holds no entry ${answer.u32()} of that digest`,
        );
      }
      case 1:
        return unsuited(`an entry of suite ${answer.u32()} this version does not read.`);
      case 2:
        return refused("a key whose staging does not wrap every member");
      case 4:
        return refused("a standing no claim has settled since the last cut");
      default:
        return refused(answer.str());
    }
  }

  static #instance(this: void): WebAssembly.Instance {
    Audience.#compiled ??= new WebAssembly.Module(unbase64(encoded));
    const instance = Audience.#kept ?? new WebAssembly.Instance(Audience.#compiled);
    Audience.#kept = undefined;
    return instance;
  }

  static #served(this: void, instance: WebAssembly.Instance, request: Uint8Array): Uint8Array {
    const { memory, room, call } = instance.exports;
    if (
      !(memory instanceof WebAssembly.Memory) ||
      typeof room !== "function" ||
      typeof call !== "function"
    )
      throw new EmbeddedInvariantError("seal: a module without its exports");
    const at = Number(room(request.length));
    new Uint8Array(memory.buffer, at, request.length).set(request);
    const from = Number(call());
    const length = new DataView(memory.buffer).getUint32(from, true);
    return new Uint8Array(memory.buffer, from + 4, length).slice();
  }
}

/** {@link Paged} */
type Refusal = ReturnType<typeof refused> | ReturnType<typeof unsuited>;

function refused(message: string) {
  return hostedError("EMBEDDED_INVALID_ARGUMENT", message);
}
