/** {@link Paged} */
import encoded from "../../dist/wasm/seal.js";
import { unbase64 } from "../lib/base64";
import { Hex } from "../lib/digest";
import { EmbeddedInvariantError, hostedError, unsuited } from "../lib/error";
import { Reader } from "../lib/reader";
import { Writer as Bytes } from "../lib/writer";
import type { Doc, Id, MutationCtx, QueryCtx } from "./server";
import { stored } from "./chunked/store";
import { Staged } from "./staged";
import type { Anchored, Paged } from "../../../../docs/spec/sync/keys.yaml";

const CALL = { judge: 0, file: 1, stands: 2, live: 3, account: 4 } as const;
const ASKS = 0;
const REFUSED = 6;
/** {@link Anchored} */
const OPEN = (1n << 64n) - 1n;
/** docs/spec/sync/keys.yaml, Staged */
const STATES = ["live", "keyed", "superseded", "reaped", "tainted"] as const;
/** {@link Anchored} */
const NOW = [undefined, "member", "dropped", "gone"] as const;

/** {@link Anchored} */
export interface Stood {
  readonly now: "member" | "dropped" | "gone";
  readonly sealer: boolean;
  readonly left: number | undefined;
}

/** {@link Paged} */
export interface Ordered {
  readonly head: ArrayBuffer;
  readonly count: number;
  readonly puts: readonly Put[];
  readonly out: readonly number[];
}

/** docs/spec/sync/keys.yaml, Staged */
export interface Stage {
  readonly key: string;
  readonly state: (typeof STATES)[number];
  readonly staged: number;
  readonly fold: ArrayBuffer;
}

/** docs/spec/sync/keys.yaml, Staged */
export interface Stager {
  readonly device: string;
  readonly account: string;
}

/** docs/spec/sync/keys.yaml, Invited */
export type Minted = Pick<Doc<"invites">, "key" | "token" | "escrow">;

/** {@link Paged} */
type Put =
  | { readonly kind: "member"; readonly member: string; readonly fold: ArrayBuffer }
  | {
      readonly kind: "node";
      readonly node: Pick<Doc<"nodes">, "at" | "account" | "device" | "rests" | "alive" | "fold">;
    }
  | { readonly kind: "invite"; readonly invite: string; readonly fold: ArrayBuffer }
  | { readonly kind: "stage"; readonly stage: Stage };

export type Wrapped = readonly [member: Uint8Array, recipient: Uint8Array];

/** {@link Paged} */
export class Audience {
  static #compiled: WebAssembly.Module | undefined;
  static #kept: WebAssembly.Instance | undefined;

  #head: ArrayBuffer | undefined;
  #count: number;
  readonly #accounts = new Map<string, Doc<"keyrings"> | null>();

  constructor(
    private readonly ctx: QueryCtx,
    private readonly keyring: Doc<"keyrings">,
  ) {
    this.#head = keyring.fold;
    this.#count = keyring.members ?? 0;
  }

  get head(): ArrayBuffer | undefined {
    return this.#head;
  }

  get count(): number {
    return this.#count;
  }

  /** {@link Anchored} */
  async judge(entry: ArrayBuffer, wraps: readonly Wrapped[]): Promise<Ordered> {
    const head = this.#head;
    const answer = await this.#call((out) => {
      out.byte(CALL.judge);
      out.bool(head !== undefined);
      if (head !== undefined) out.raw(new Uint8Array(head));
      out.bytes(new Uint8Array(entry));
      Audience.#wraps(out, wraps);
    });
    const ordered = {
      head: stored(answer.bytes()),
      count: answer.u32(),
      puts: answer.list(() => Audience.#put(answer)),
      out: answer.list(() => answer.u32()),
    };
    this.#head = ordered.head;
    this.#count = ordered.count;
    return ordered;
  }

  async write(
    ctx: MutationCtx,
    { puts, out }: Ordered,
    beside: { readonly stager?: Stager | undefined; readonly minted?: Minted | undefined },
  ): Promise<boolean> {
    let ended = false;
    for (const put of puts) {
      switch (put.kind) {
        case "member":
          await this.#member(ctx, put.member, put.fold);
          break;
        case "node": {
          const held = await this.#node(put.node.at);
          const row = { keyring: this.keyring._id, ...put.node };
          if (held === null) await ctx.db.insert("nodes", row);
          else await ctx.db.replace("nodes", held._id, row);
          break;
        }
        case "invite": {
          const held = await this.#invite(put.invite);
          if (held !== null) await ctx.db.patch("invites", held._id, { fold: put.fold });
          else if (beside.minted !== undefined)
            await ctx.db.insert("invites", {
              keyring: this.keyring._id,
              invite: put.invite,
              ...beside.minted,
              state: "open",
              fold: put.fold,
            });
          else throw new EmbeddedInvariantError(`an invite ${put.invite} no entry minted`);
          break;
        }
        case "stage":
          await this.stage(ctx, put.stage, beside.stager);
          ended ||= put.stage.state !== "live" && put.stage.state !== "keyed";
          break;
      }
    }
    for (const at of out) {
      const held = await this.#node(at);
      if (held !== null) await ctx.db.delete("nodes", held._id);
    }
    return ended;
  }

  /** docs/spec/sync/keys.yaml, Staged */
  async file(id: Uint8Array, wraps: readonly Wrapped[]): Promise<Stage> {
    const head = this.#head;
    if (head === undefined) throw refused(`a staging in keyring ${this.keyring.root} with no root`);
    const answer = await this.#call((out) => {
      out.byte(CALL.file);
      out.raw(new Uint8Array(head));
      out.raw(id);
      Audience.#wraps(out, wraps);
    });
    return Audience.#staged(answer);
  }

  /** docs/spec/sync/keys.yaml, Staged */
  async stage(ctx: MutationCtx, stage: Stage, stager: Stager | undefined): Promise<void> {
    const held = await Staged.held(this.ctx.db, this.keyring._id, stage.key);
    if (held !== null) await ctx.db.patch("stagings", held._id, stage);
    else if (stager !== undefined)
      await ctx.db.insert("stagings", { keyring: this.keyring._id, ...stager, ...stage });
    else throw new EmbeddedInvariantError(`a staging of ${stage.key} no device made`);
  }

  /** {@link Anchored} */
  async stands(member: string): Promise<Stood | undefined> {
    const head = this.#head;
    const account = Hex.decode(member);
    if (head === undefined || account?.length !== 32) return undefined;
    const answer = await this.#call((out) => {
      out.byte(CALL.stands);
      out.raw(new Uint8Array(head));
      out.raw(account);
    });
    const now = NOW[answer.tag(4)];
    const sealer = answer.bool();
    answer.u32();
    if (answer.bool()) answer.take(32);
    const left = answer.bool() ? answer.u32() : undefined;
    return now === undefined ? undefined : { now, sealer, left };
  }

  /** docs/spec/sync/keys.yaml, Invited */
  async live(invite: string): Promise<boolean> {
    const head = this.#head;
    const entry = Hex.decode(invite);
    if (head === undefined || entry?.length !== 32) return false;
    const answer = await this.#call((out) => {
      out.byte(CALL.live);
      out.raw(new Uint8Array(head));
      out.raw(entry);
    });
    return answer.bool();
  }

  /** {@link Anchored} */
  async tenures(ctx: MutationCtx, entry: ArrayBuffer, at: number): Promise<void> {
    const open = await ctx.db
      .query("tenures")
      .withIndex("by_keyring_and_until", (q) =>
        q.eq("keyring", this.keyring._id).eq("until", undefined),
      )
      .collect();
    const answer = await this.#call((out) => {
      out.byte(CALL.account);
      out.bytes(new Uint8Array(entry));
      out.u64(BigInt(at));
      out.count(open.length);
      for (const { device, from } of open) Audience.#tenure(out, device, from, undefined);
    });
    for (const _ of Array.from({ length: answer.count() })) {
      const device = Hex.encode(answer.take(32));
      const from = Number(answer.u64());
      const until = answer.u64();
      const held = open.find((each) => each.device === device && each.from === from);
      if (until === OPEN)
        await ctx.db.insert("tenures", { keyring: this.keyring._id, device, from });
      else if (held !== undefined)
        await ctx.db.patch("tenures", held._id, { until: Number(until) });
    }
  }

  async #call(write: (out: Bytes) => void): Promise<Reader> {
    const lent: Array<{ readonly of: Uint8Array; readonly rows: readonly Uint8Array[] }> = [];
    for (;;) {
      const answer = new Reader(
        Audience.#served(
          Bytes.encode((out) => {
            write(out);
            out.count(lent.length);
            for (const { of, rows } of lent) {
              out.raw(of);
              out.count(rows.length);
              for (const row of rows) out.bytes(row);
            }
          }),
        ),
      );
      const tag = answer.tag(7);
      if (tag === REFUSED) Audience.#refuse(answer);
      if (tag !== ASKS) return answer;
      const asks = answer.list(() => this.#ask(answer));
      lent.push(...(await Promise.all(asks.map(async (read) => await read()))));
    }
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
    const tag = of.tag(17);
    const hex = (length: number) => Hex.encode(of.take(length));
    const db = this.ctx.db;
    const keyring = this.keyring._id;
    const one = (row: ArrayBuffer | undefined) => (row === undefined ? [] : [row]);
    const folds = (rows: ReadonlyArray<{ fold: ArrayBuffer }>) => rows.map(({ fold }) => fold);
    const marked = (row: unknown) => (row === null ? [] : [new Uint8Array([1]).buffer]);
    switch (tag) {
      case 0: {
        const member = hex(32);
        return async () => one((await this.#standing(member))?.fold);
      }
      case 1: {
        const at = of.u32();
        return async () => one((await this.#node(at))?.fold);
      }
      case 2:
      case 3: {
        const account = hex(32);
        const device = hex(32);
        const rests = tag === 2 ? of.u32() : undefined;
        return async () =>
          folds(
            await db
              .query("nodes")
              .withIndex("by_keyring_and_signer", (q) => {
                const signer = q
                  .eq("keyring", keyring)
                  .eq("account", account)
                  .eq("device", device)
                  .eq("alive", true);
                return rests === undefined ? signer : signer.eq("rests", rests);
              })
              .collect(),
          );
      }
      case 4: {
        const rests = of.u32();
        return async () =>
          folds(
            await db
              .query("nodes")
              .withIndex("by_keyring_and_rests", (q) =>
                q.eq("keyring", keyring).eq("rests", rests).eq("alive", true),
              )
              .collect(),
          );
      }
      case 5: {
        const invite = hex(32);
        return async () => one((await this.#invite(invite))?.fold);
      }
      case 6: {
        const key = hex(16);
        return async () =>
          marked(
            await db
              .query("entries")
              .withIndex("by_keyring_and_key", (q) => q.eq("keyring", keyring).eq("key", key))
              .first(),
          );
      }
      case 7: {
        const name = hex(32);
        return async () =>
          marked(
            await db
              .query("entries")
              .withIndex("by_keyring_and_name", (q) => q.eq("keyring", keyring).eq("name", name))
              .first(),
          );
      }
      case 8: {
        const account = hex(32);
        const length = of.u32();
        return async () => {
          const log = await this.#account(account);
          return one(
            log === null ? undefined : (await Audience.entry(db, log._id, length - 1))?.bytes,
          );
        };
      }
      case 9: {
        const account = hex(32);
        const device = hex(32);
        const length = of.u32();
        return async () => {
          const log = await this.#account(account);
          if (log === null) return [];
          const held = await db
            .query("tenures")
            .withIndex("by_keyring_and_device_and_from", (q) =>
              q.eq("keyring", log._id).eq("device", device).lt("from", length),
            )
            .order("desc")
            .first();
          return held === null ? [] : [Audience.#held(held)];
        };
      }
      case 10: {
        const account = hex(32);
        const after = of.u32();
        const before = of.u32();
        return async () => {
          const log = await this.#account(account);
          if (log === null) return [];
          const closed = await db
            .query("tenures")
            .withIndex("by_keyring_and_until", (q) =>
              q.eq("keyring", log._id).gte("until", after).lt("until", before),
            )
            .collect();
          return closed.map((held) => Audience.#held(held));
        };
      }
      case 11: {
        const account = hex(32);
        const length = of.u32();
        return async () => {
          const log = await this.#account(account);
          return log === null ? [] : one(await this.#recipient(log._id, length));
        };
      }
      case 12: {
        const length = of.u32();
        return async () => {
          const old = await this.#succeeded();
          return one(
            old === null ? undefined : (await Audience.entry(db, old._id, length - 1))?.bytes,
          );
        };
      }
      case 13: {
        const after = of.u32();
        const before = of.u32();
        return async () => {
          const old = await this.#succeeded();
          if (old === null) return [];
          const removes = await db
            .query("entries")
            .withIndex("by_keyring_and_removed_and_at", (q) =>
              q
                .eq("keyring", old._id)
                .eq("removed", true)
                .gte("at", after)
                .lt("at", before - 1),
            )
            .collect();
          return removes.map(({ bytes }) => bytes);
        };
      }
      case 14:
        return async () =>
          folds(
            await db
              .query("stagings")
              .withIndex("by_keyring_and_state_and_device", (q) =>
                q.eq("keyring", keyring).eq("state", "live"),
              )
              .collect(),
          );
      case 15: {
        const key = hex(16);
        return async () => one((await Staged.held(db, keyring, key))?.fold);
      }
      default: {
        const key = hex(16);
        const member = hex(32);
        return async () => one((await Staged.wrap(db, keyring, key, member))?.recipient);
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

  async #account(root: string): Promise<Doc<"keyrings"> | null> {
    const held = this.#accounts.get(root);
    if (held !== undefined) return held;
    const log = await Audience.log(this.ctx.db, root);
    this.#accounts.set(root, log);
    return log;
  }

  async #succeeded(): Promise<Doc<"keyrings"> | null> {
    const { succeeds } = this.keyring;
    return succeeds === undefined ? null : await this.#account(succeeds);
  }

  /** docs/spec/sync/keys.yaml, Recipient */
  async #recipient(keyring: Id<"keyrings">, length: number): Promise<ArrayBuffer | undefined> {
    const tip = await Audience.entry(this.ctx.db, keyring, length - 1);
    if (tip === null || tip.generations === 0) return undefined;
    const keyed = await this.ctx.db
      .query("entries")
      .withIndex("by_keyring_and_generations", (q) =>
        q.eq("keyring", keyring).eq("generations", tip.generations),
      )
      .first();
    const name = keyed?.name === undefined ? undefined : Hex.decode(keyed.name);
    return name === undefined ? undefined : stored(name);
  }

  #standing(member: string): Promise<Doc<"standings"> | null> {
    return this.ctx.db
      .query("standings")
      .withIndex("by_keyring_and_member", (q) =>
        q.eq("keyring", this.keyring._id).eq("member", member),
      )
      .unique();
  }

  async #member(ctx: MutationCtx, member: string, fold: ArrayBuffer): Promise<void> {
    const held = await this.#standing(member);
    if (held === null)
      await ctx.db.insert("standings", { keyring: this.keyring._id, member, fold });
    else await ctx.db.patch("standings", held._id, { fold });
  }

  #node(at: number): Promise<Doc<"nodes"> | null> {
    return this.ctx.db
      .query("nodes")
      .withIndex("by_keyring_and_at", (q) => q.eq("keyring", this.keyring._id).eq("at", at))
      .unique();
  }

  #invite(invite: string): Promise<Doc<"invites"> | null> {
    return this.ctx.db
      .query("invites")
      .withIndex("by_keyring_and_invite", (q) =>
        q.eq("keyring", this.keyring._id).eq("invite", invite),
      )
      .unique();
  }

  static #put(this: void, answer: Reader): Put {
    switch (answer.tag(4)) {
      case 0: {
        const member = Hex.encode(answer.take(32));
        return { kind: "member", member, fold: stored(answer.bytes()) };
      }
      case 1: {
        const at = answer.u32();
        const account = Hex.encode(answer.take(32));
        const device = Hex.encode(answer.take(32));
        const rests = answer.u32();
        const alive = answer.bool();
        const fold = stored(answer.bytes());
        return { kind: "node", node: { at, account, device, rests, alive, fold } };
      }
      case 2: {
        const invite = Hex.encode(answer.take(32));
        return { kind: "invite", invite, fold: stored(answer.bytes()) };
      }
      default:
        return { kind: "stage", stage: Audience.#staged(answer) };
    }
  }

  static #staged(this: void, answer: Reader): Stage {
    const fold = stored(answer.bytes());
    const state = STATES[answer.byte()];
    if (state === undefined) return answer.refuse("a staging's state");
    const key = Hex.encode(new Uint8Array(fold, 0, 16));
    return { key, state, staged: answer.u32(), fold };
  }

  static #wraps(this: void, out: Bytes, wraps: readonly Wrapped[]): void {
    out.count(wraps.length);
    for (const [member, recipient] of wraps) {
      out.raw(member);
      out.raw(recipient);
    }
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

  static #held(this: void, { device, from, until }: Doc<"tenures">): ArrayBuffer {
    return stored(Bytes.encode((out) => Audience.#tenure(out, device, from, until)));
  }

  static #refuse(this: void, answer: Reader): never {
    switch (answer.tag(4)) {
      case 0: {
        const account = Hex.encode(answer.take(32));
        throw refused(
          `an entry anchored where account ${account} holds no entry ${answer.u32()} of that digest`,
        );
      }
      case 1:
        throw unsuited(`an entry of suite ${answer.u32()} this version does not read.`);
      case 2:
        throw refused("a key whose staging does not wrap every member");
      default:
        throw refused(answer.str());
    }
  }

  static #served(this: void, request: Uint8Array): Uint8Array {
    Audience.#compiled ??= new WebAssembly.Module(unbase64(encoded));
    const instance = Audience.#kept ?? new WebAssembly.Instance(Audience.#compiled);
    Audience.#kept = undefined;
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
    const answer = new Uint8Array(memory.buffer, from + 4, length).slice();
    Audience.#kept = instance;
    return answer;
  }
}

function refused(message: string) {
  return hostedError("EMBEDDED_INVALID_ARGUMENT", message);
}
