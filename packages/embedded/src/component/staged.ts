import { v, type Infer } from "convex/values";

import { Hex } from "../lib/digest";
import { EmbeddedError, hostedError } from "../lib/error";
import { Reader } from "../lib/reader";
import { readWrap } from "../lib/sealed";
import type { recipientValidator, wrapValidator } from "./keyring";
import type { Named } from "./named";
import type { Doc, MutationCtx } from "./server";
import type { Paged, Staged as Rule } from "../../../../docs/spec/sync/keys.yaml";

export const stagingStateValidator = v.union(
  v.literal("live"),
  v.literal("keyed"),
  v.literal("superseded"),
  v.literal("reaped"),
  v.literal("tainted"),
);

type Staging = Doc<"stagings">;
type Wrap = Infer<typeof wrapValidator>;
type Recipient = Infer<typeof recipientValidator>;

/**
 * The generations staged on one audience within one call ({@link Rule}): a device files its
 * wraps of a fresh generation under its id, page by page, before the `Key` naming it, so a
 * generation of any audience lands in calls Convex's bounds hold ({@link Paged}). A staging is
 * its stager's alone, a `Remove` of a member it wrapped taints it, and its `Key` lands only once
 * it holds one wrap of every member; each check runs in the transaction of the write it guards.
 */
export class Staged {
  #live: Staging[] | undefined;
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

  /** A staging page: `device`'s wraps and recipients of `key`, a generation the log does not hold. */
  async stage(
    key: string,
    device: string,
    account: string,
    wraps: Wrap[],
    recipients: Recipient[],
  ): Promise<void> {
    const logged = await this.ctx.db
      .query("entries")
      .withIndex("by_keyring_and_key", (q) => q.eq("keyring", this.keyring._id).eq("key", key))
      .first();
    if (logged !== null) throw refused(`a staging of generation ${key}, which the log holds`);
    await this.#file(await this.#head(key, device, account), wraps, recipients);
  }

  /**
   * The `Key` of `key` signed by `device` for `account`, the call's own wraps and recipients of it
   * filed: admitted only while its staging is live and holds one wrap of each of the `members`
   * the log names at its place. It reaps every other live staging, and supersedes the generation
   * `previous`'s.
   */
  async key(
    key: string,
    device: string,
    account: string,
    wraps: Wrap[],
    recipients: Recipient[],
    members: number,
    previous: string | undefined,
  ): Promise<void> {
    const head = await this.#head(key, device, account);
    const staged = await this.#file(head, wraps, recipients);
    if (staged !== members)
      throw refused(`a key of ${staged} staged wraps for ${members} members of ${this.#root}`);
    await this.ctx.db.patch("stagings", head._id, { state: "keyed" });
    for (const other of await this.#lives())
      if (other._id !== head._id && other.state === "live") await this.#end(other, "reaped");
    if (previous === undefined) return;
    const before = await this.#staging(previous);
    if (before?.state === "keyed") await this.#end(before, "superseded");
  }

  /** A `Remove` of `member`: each live staging holding a wrap to it tainted. */
  async removed(member: string): Promise<void> {
    for (const head of await this.#lives()) {
      if (head.state !== "live") continue;
      const wrap = await this.ctx.db
        .query("wraps")
        .withIndex("by_keyring_and_key_and_member", (q) =>
          q.eq("keyring", this.keyring._id).eq("key", head.key).eq("member", member),
        )
        .unique();
      if (wrap !== null) await this.#end(head, "tainted");
    }
  }

  async #end(head: Staging, state: "reaped" | "superseded" | "tainted"): Promise<void> {
    await this.ctx.db.patch("stagings", head._id, { state });
    head.state = state;
    this.#reaping = true;
  }

  async #lives(): Promise<Staging[]> {
    this.#live ??= await this.ctx.db
      .query("stagings")
      .withIndex("by_keyring_and_state", (q) =>
        q.eq("keyring", this.keyring._id).eq("state", "live"),
      )
      .collect();
    return this.#live;
  }

  async #staging(key: string): Promise<Staging | null> {
    return await this.ctx.db
      .query("stagings")
      .withIndex("by_keyring_and_key", (q) => q.eq("keyring", this.keyring._id).eq("key", key))
      .unique();
  }

  /** The live staging of `key`, `device`'s own, begun by its first page. */
  async #head(key: string, device: string, account: string): Promise<Staging> {
    const held = await this.#staging(key);
    if (held !== null) {
      if (held.state !== "live")
        throw refused(`generation ${key} of ${this.#root} is ${held.state}, staged no more`);
      if (held.device !== device || held.account !== account)
        throw refused(`generation ${key} of ${this.#root} staged by another device`);
      return held;
    }
    const id = await this.ctx.db.insert("stagings", {
      keyring: this.keyring._id,
      key,
      device,
      account,
      staged: 0,
      state: "live",
    });
    const head = await this.ctx.db.get("stagings", id);
    if (head === null) throw refused(`generation ${key} of ${this.#root} was not staged`);
    (await this.#lives()).push(head);
    return head;
  }

  /**
   * Files a page of `head`'s wraps, each to a member the log names, and its recipients, answering
   * how many wraps it holds: a row sent again as it was filed is the one filed, one that differs
   * refused, so a page whose answer was lost is sent again whole.
   */
  async #file(head: Staging, wraps: Wrap[], recipients: Recipient[]): Promise<number> {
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
        if (same(held.bytes, wrap.bytes) && same(held.recipient, wrap.recipient)) continue;
        throw refused(`a second wrap to ${wrap.member} of ${this.#root}`);
      }
      await this.ctx.db.insert("wraps", { keyring: this.keyring._id, ...wrap });
      staged += 1;
    }
    for (const recipient of recipients) {
      if (Hex.decode(recipient.member)?.length !== 32 || recipient.recipient.byteLength !== 32)
        throw refused("a recipient's member or key is not 32 bytes");
      const held = await this.ctx.db
        .query("recipients")
        .withIndex("by_keyring_and_key_and_member", (q) =>
          q.eq("keyring", this.keyring._id).eq("key", head.key).eq("member", recipient.member),
        )
        .unique();
      if (held !== null) {
        if (held.kind === recipient.kind && same(held.recipient, recipient.recipient)) continue;
        throw refused(`a second recipient ${recipient.member} of ${head.key}`);
      }
      await this.ctx.db.insert("recipients", {
        keyring: this.keyring._id,
        key: head.key,
        ...recipient,
      });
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
