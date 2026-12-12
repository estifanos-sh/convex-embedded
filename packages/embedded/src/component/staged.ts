import { v, type Infer } from "convex/values";

import { Hex } from "../lib/digest";
import { EmbeddedError, hostedError, unsuited } from "../lib/error";
import { Reader } from "../lib/reader";
import { type Entry, readWrap } from "../lib/sealed";
import { Suite } from "../lib/suite";
import type { wrapValidator } from "./keyring";
import type { Named } from "./named";
import type { Doc, MutationCtx } from "./server";
import type { Paged, Sealer, Staged as Rule } from "../../../../docs/spec/sync/keys.yaml";

export const stagingStateValidator = () =>
  v.union(
    v.literal("live"),
    v.literal("keyed"),
    v.literal("superseded"),
    v.literal("reaped"),
    v.literal("tainted"),
  );

type Stage = Doc<"stagings">;
type Wrap = Infer<ReturnType<typeof wrapValidator>>;
/** A signed entry as one call carries it, beside its digest. */
export type Signed = { entry: Entry; bytes: ArrayBuffer; digest: string };

/**
 * The generations staged on one audience within one call ({@link Rule}): a device files its
 * wraps of a fresh generation under its id, and the `Remove`s its `Key` follows as a run chained
 * from the log's head, page by page, before the `Key` naming it, so a generation of any audience
 * lands in calls Convex's bounds hold ({@link Paged}). A staging is its stager's alone, a `Remove`
 * of a member it wrapped taints it, and its `Key` lands only once it holds one wrap of every
 * member, its run then the log's; each check runs in the transaction of the write it guards.
 */
export class Staged {
  #live: Stage[] | undefined;
  #reaping = false;

  constructor(
    private readonly ctx: MutationCtx,
    private readonly keyring: Doc<"keyrings">,
    private readonly named: Named,
  ) {}

  /** Whether a staging was reaped, superseded or tainted, which the reap pass then clears. */
  get reaping(): boolean {
    return this.#reaping;
  }

  /**
   * A staging page: `device`'s wraps of `key`, a generation the log does not hold, and the
   * `removes` its `Key` follows, the first on the log's head starting a fresh run and every other
   * on the run's tip.
   */
  async stage(
    key: string,
    device: string,
    account: string,
    wraps: Wrap[],
    removes: Signed[],
  ): Promise<void> {
    const logged = await this.ctx.db
      .query("entries")
      .withIndex("by_keyring_and_key", (q) => q.eq("keyring", this.keyring._id).eq("key", key))
      .first();
    if (logged !== null) throw refused(`a staging of generation ${key}, which the log holds`);
    const head = await this.#head(key, device, account);
    if (removes.length > 0) await this.#run(head, removes);
    else if (head.count > 0 && head.base === this.keyring.head) this.named.commit(key, head.run);
    await this.#file(head, wraps);
  }

  /**
   * The run of `key`'s staging the entries of a call whose first names `prev` follow: its
   * `Remove`s, chained from the log's head, become the log's with that call's `Key`.
   */
  async run(key: string, prev: string): Promise<Stage | undefined> {
    const head = await this.#staging(key);
    if (head?.state !== "live" || head.count === 0) return undefined;
    if (head.base !== this.keyring.head || head.tip !== prev) return undefined;
    this.named.commit(key, head.run);
    return head;
  }

  /**
   * The `Key` of `key` signed by `device` for `account`, the call's own wraps of it filed:
   * admitted only while its staging is live and holds one wrap of each of the `members` the log
   * names at its place. It reaps every other live staging, and supersedes the generation
   * `previous`'s.
   */
  async key(
    key: string,
    device: string,
    account: string,
    wraps: Wrap[],
    members: number,
    previous: string | undefined,
  ): Promise<void> {
    const head = await this.#head(key, device, account);
    const staged = await this.#file(head, wraps);
    if (staged !== members)
      throw refused(`a key of ${staged} staged wraps for ${members} members of ${this.#root}`);
    await this.ctx.db.patch("stagings", head._id, { state: "keyed" });
    for (const other of await this.#lives()) {
      if (other._id === head._id) other.state = "keyed";
      else if (other.state === "live") await this.#end(other, "reaped");
    }
    if (previous === undefined) return;
    const before = await this.#staging(previous);
    if (before?.state === "keyed") await this.#end(before, "superseded");
  }

  /** A `Remove` of `member`: each live staging holding a wrap to it tainted. */
  async removed(member: string): Promise<void> {
    for (const head of await this.#lives()) {
      if (head.state !== "live") continue;
      if (await this.#wrapped(head.key, member)) await this.#end(head, "tainted");
    }
  }

  /**
   * Files `removes` in `head`'s run: one on the log's head starts the next run, the rows of the
   * one before left to the reap pass; each names a member or sealer the log names past the run,
   * whom the staging wraps nothing, a sealer's counted apart ({@link Sealer}).
   */
  async #run(head: Stage, removes: Signed[]): Promise<void> {
    const first = removes[0];
    if (first === undefined) return;
    if (Hex.encode(first.entry.body.prev) === this.keyring.head) {
      if (head.count > 0) this.#reaping = true;
      head.run += 1;
      head.base = this.keyring.head;
      head.from = this.keyring.length;
      head.count = 0;
      head.sealers = 0;
      head.tip = this.keyring.head;
    } else if (head.base !== this.keyring.head)
      throw refused(`a staged run of ${this.#root} the log has moved past`);
    this.named.commit(head.key, head.run);
    for (const { entry, bytes, digest } of removes) {
      if (Hex.encode(entry.body.prev) !== head.tip)
        throw refused(`a staged entry whose prev is not its run's tip in ${this.#root}`);
      const { op } = entry.body;
      if (op.op !== "remove") throw refused(`a staged \`${op.op}\`, which only a call appends`);
      const member = Hex.encode(op.member.key);
      const seat = await this.named.remove(member);
      if (seat === undefined)
        throw refused(`a staged \`Remove\` of ${member}, which ${this.#root} does not name`);
      if (seat === "sealer") head.sealers = (head.sealers ?? 0) + 1;
      if (await this.#wrapped(head.key, member))
        throw refused(`a staged \`Remove\` of ${member}, whom its staging wraps`);
      await this.ctx.db.insert("entries", {
        keyring: this.keyring._id,
        at: head.from + head.count,
        bytes,
        generations: this.keyring.generations,
        member,
        removed: true,
        staged: head.key,
        run: head.run,
      });
      head.count += 1;
      head.tip = digest;
    }
    const { run, base, from, count, sealers, tip } = head;
    await this.ctx.db.patch("stagings", head._id, { run, base, from, count, sealers, tip });
  }

  async #wrapped(key: string, member: string): Promise<boolean> {
    const wrap = await this.ctx.db
      .query("wraps")
      .withIndex("by_keyring_and_key_and_member", (q) =>
        q.eq("keyring", this.keyring._id).eq("key", key).eq("member", member),
      )
      .unique();
    return wrap !== null;
  }

  async #end(head: Stage, state: "reaped" | "superseded" | "tainted"): Promise<void> {
    await this.ctx.db.patch("stagings", head._id, { state });
    head.state = state;
    this.#reaping = true;
  }

  async #lives(): Promise<Stage[]> {
    this.#live ??= await this.ctx.db
      .query("stagings")
      .withIndex("by_keyring_and_state", (q) =>
        q.eq("keyring", this.keyring._id).eq("state", "live"),
      )
      .collect();
    return this.#live;
  }

  async #staging(key: string): Promise<Stage | null> {
    return await this.ctx.db
      .query("stagings")
      .withIndex("by_keyring_and_key", (q) => q.eq("keyring", this.keyring._id).eq("key", key))
      .unique();
  }

  /** The live staging of `key`, `device`'s own, begun by its first page. */
  async #head(key: string, device: string, account: string): Promise<Stage> {
    const held = await this.#staging(key);
    if (held !== null) {
      if (held.state !== "live")
        throw refused(`generation ${key} of ${this.#root} is ${held.state}, staged no more`);
      if (held.device !== device || held.account !== account)
        throw refused(`generation ${key} of ${this.#root} staged by another device`);
      return held;
    }
    for (const other of await this.#lives())
      if (other.device === device && other.state === "live") await this.#end(other, "reaped");
    const id = await this.ctx.db.insert("stagings", {
      keyring: this.keyring._id,
      key,
      device,
      account,
      staged: 0,
      state: "live",
      run: 0,
      base: this.keyring.head,
      from: this.keyring.length,
      count: 0,
      tip: this.keyring.head,
    });
    const head = await this.ctx.db.get("stagings", id);
    if (head === null) throw refused(`generation ${key} of ${this.#root} was not staged`);
    (await this.#lives()).push(head);
    return head;
  }

  /**
   * Files a page of `head`'s wraps, each to a member the log names, those whose recipient its
   * `Key` files marked so, answering how many wraps it holds: a row sent again as it was filed is
   * the one filed, one that differs refused, so a page whose answer was lost is sent again whole.
   */
  async #file(head: Stage, wraps: Wrap[]): Promise<number> {
    let staged = head.staged;
    for (const wrap of wraps) {
      if (wrap.key !== head.key)
        throw refused(`a wrap of ${wrap.key} beside the generation ${head.key} it stages`);
      ensureWrap(wrap.bytes);
      if (Hex.decode(wrap.member)?.length !== 32 || wrap.recipient.byteLength !== 32)
        throw refused("a wrap's member or recipient is not 32 bytes");
      if (!(await this.named.holds(wrap.member)))
        throw refused(`a staged wrap to ${wrap.member}, which ${this.#root} does not name`);
      const held = await this.ctx.db
        .query("wraps")
        .withIndex("by_keyring_and_key_and_member", (q) =>
          q.eq("keyring", this.keyring._id).eq("key", head.key).eq("member", wrap.member),
        )
        .unique();
      if (held !== null) {
        if (
          same(held.bytes, wrap.bytes) &&
          same(held.recipient, wrap.recipient) &&
          held.kind === wrap.kind &&
          held.filed === wrap.filed
        )
          continue;
        throw refused(`a second wrap to ${wrap.member} of ${this.#root}`);
      }
      await this.ctx.db.insert("wraps", { keyring: this.keyring._id, ...wrap });
      staged += 1;
    }
    if (staged !== head.staged) {
      await this.ctx.db.patch("stagings", head._id, { staged });
      head.staged = staged;
    }
    return staged;
  }

  get #root(): string {
    return this.keyring.root;
  }
}

function same(left: ArrayBuffer, right: ArrayBuffer): boolean {
  return Hex.encode(new Uint8Array(left)) === Hex.encode(new Uint8Array(right));
}

function ensureWrap(bytes: ArrayBuffer): void {
  try {
    if (Suite.decode(new Uint8Array(bytes)) === undefined)
      throw unsuited("a wrap names a suite this version does not read.");
    const input = new Reader(new Uint8Array(bytes));
    readWrap(input);
    input.finish();
  } catch (error) {
    if (error instanceof EmbeddedError)
      throw refused(`a wrap the layout refuses: ${error.message}`);
    throw error;
  }
}

function refused(message: string) {
  return hostedError("EMBEDDED_INVALID_ARGUMENT", message);
}
