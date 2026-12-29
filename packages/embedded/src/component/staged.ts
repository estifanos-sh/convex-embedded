import { v, type Infer } from "convex/values";

import { Hex } from "../lib/digest";
import { EmbeddedError, hostedError, unsuited } from "../lib/error";
import { Reader } from "../lib/reader";
import { readWrap } from "../lib/sealed";
import { Suite } from "../lib/suite";
import type { Wrapped } from "./audience";
import type { wrapValidator } from "./keyring";
import type { Doc, Id, MutationCtx, QueryCtx } from "./server";
import type { Paged, Staged as Rule } from "../../../../docs/spec/sync/keys.yaml";

export const stagingStateValidator = () =>
  v.union(
    v.literal("live"),
    v.literal("keyed"),
    v.literal("superseded"),
    v.literal("reaped"),
    v.literal("tainted"),
  );

type Wrap = Infer<ReturnType<typeof wrapValidator>>;

/** {@link Rule}, {@link Paged} */
export class Staged {
  #reaping = false;

  constructor(
    private readonly ctx: MutationCtx,
    private readonly keyring: Doc<"keyrings">,
  ) {}

  /** docs/spec/sync/keys.yaml, Retained */
  get reaping(): boolean {
    return this.#reaping;
  }

  /** docs/spec/sync/keys.yaml, Retained */
  ended(): void {
    this.#reaping = true;
  }

  /** docs/spec/sync/keys.yaml, Staged */
  async claim(key: string, device: string, account: string): Promise<void> {
    const held = await Staged.held(this.ctx.db, this.keyring._id, key);
    if (held !== null) {
      if (held.state !== "live")
        throw refused(`generation ${key} of ${this.#root} is ${held.state}, staged no more`);
      if (held.device !== device || held.account !== account)
        throw refused(`generation ${key} of ${this.#root} staged by another device`);
      return;
    }
    for (const other of await this.ctx.db
      .query("stagings")
      .withIndex("by_keyring_and_state_and_device", (q) =>
        q.eq("keyring", this.keyring._id).eq("state", "live").eq("device", device),
      )
      .collect()) {
      await this.ctx.db.patch("stagings", other._id, { state: "reaped" });
      this.ended();
    }
  }

  /** docs/spec/sync/keys.yaml, Staged */
  async supersede(key: string): Promise<void> {
    const before = await Staged.held(this.ctx.db, this.keyring._id, key);
    if (before?.state !== "keyed") return;
    await this.ctx.db.patch("stagings", before._id, { state: "superseded" });
    this.ended();
  }

  /** docs/spec/sync/keys.yaml, Staged */
  read(wraps: readonly Wrap[]): Wrapped[] {
    return wraps.map((wrap) => {
      ensureWrap(wrap.bytes);
      const member = Hex.decode(wrap.member);
      if (member?.length !== 32 || wrap.recipient.byteLength !== 32)
        throw refused("a wrap's member or recipient is not 32 bytes");
      return [member, new Uint8Array(wrap.recipient)];
    });
  }

  /** docs/spec/sync/keys.yaml, Staged */
  async file(wraps: readonly Wrap[]): Promise<void> {
    for (const wrap of wraps) {
      const held = await Staged.wrap(this.ctx.db, this.keyring._id, wrap.key, wrap.member);
      if (held === null) await this.ctx.db.insert("wraps", { keyring: this.keyring._id, ...wrap });
      else if (
        !same(held.bytes, wrap.bytes) ||
        !same(held.recipient, wrap.recipient) ||
        held.kind !== wrap.kind
      )
        throw refused(`a second wrap to ${wrap.member} of ${this.#root}`);
    }
  }

  /** docs/spec/sync/keys.yaml, Retained */
  static async wrap(
    this: void,
    db: QueryCtx["db"],
    keyring: Id<"keyrings">,
    key: string,
    member: string,
  ): Promise<Doc<"wraps"> | null> {
    return await db
      .query("wraps")
      .withIndex("by_keyring_and_key_and_member", (q) =>
        q.eq("keyring", keyring).eq("key", key).eq("member", member),
      )
      .unique();
  }

  /** docs/spec/sync/keys.yaml, Staged */
  static async held(
    this: void,
    db: QueryCtx["db"],
    keyring: Id<"keyrings">,
    key: string,
  ): Promise<Doc<"stagings"> | null> {
    return await db
      .query("stagings")
      .withIndex("by_keyring_and_key", (q) => q.eq("keyring", keyring).eq("key", key))
      .unique();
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
