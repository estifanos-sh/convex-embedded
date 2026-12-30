import { v, type Infer } from "convex/values";

import { Hex } from "../lib/digest";
import { EmbeddedError, hostedError, unsuited } from "../lib/error";
import { Reader } from "../lib/reader";
import { readWrap } from "../lib/sealed";
import { Suite } from "../lib/suite";
import type { Audience } from "./audience";
import type { Append, wrapValidator } from "./keyring";
import type { Doc, Id, MutationCtx, QueryCtx } from "./server";
import type { Paged, Staged as Rule } from "../../../../docs/spec/sync/keys.yaml";

export const stagingStateValidator = () =>
  v.union(v.literal("staged"), v.literal("keyed"), v.literal("superseded"), v.literal("reaped"));

/** {@link Rule} */
export const unwrappedValidator = () => v.union(v.literal("mark"), v.literal("left"));

type Wrap = Infer<ReturnType<typeof wrapValidator>>;

/** {@link Rule} */
export type Claimed =
  | Wrap
  | {
      readonly key: string;
      readonly member: string;
      readonly kind: Infer<ReturnType<typeof unwrappedValidator>>;
    };

/** docs/spec/sync/keys.yaml, Anchored */
export interface Noded {
  readonly claim: "node";
  readonly node: number;
}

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

  /** docs/spec/sync/keys.yaml, Staged */
  async claim(key: string, device: string, account: string): Promise<void> {
    const held = await Staged.held(this.ctx.db, this.keyring._id, key);
    if (held !== null) {
      if (held.state !== "staged")
        throw refused(`generation ${key} of ${this.#root} is ${held.state}, staged no more`);
      if (held.device !== device || held.account !== account)
        throw refused(`generation ${key} of ${this.#root} staged by another device`);
      return;
    }
    for (const other of await this.ctx.db
      .query("stagings")
      .withIndex("by_keyring_and_state_and_device", (q) =>
        q.eq("keyring", this.keyring._id).eq("state", "staged").eq("device", device),
      )
      .collect()) {
      await this.ctx.db.patch("stagings", other._id, { state: "reaped" });
      this.#reaping = true;
    }
  }

  /** docs/spec/sync/keys.yaml, Staged */
  async supersede(key: string): Promise<void> {
    const before = await Staged.held(this.ctx.db, this.keyring._id, key);
    if (before?.state !== "keyed") return;
    await this.ctx.db.patch("stagings", before._id, { state: "superseded" });
    this.#reaping = true;
  }

  /** docs/spec/sync/keys.yaml, Staged */
  static claims(this: void, call: Pick<Append, "wraps" | "claims">, generation: string): Claimed[] {
    const wraps = call.wraps.filter(({ key }) => key === generation).map(ensureWrap);
    const unwrapped = (call.claims ?? [])
      .filter((claim) => claim.claim !== "node")
      .map(({ key, member, claim }) => ({ key, member, kind: claim }));
    if (unwrapped.some(({ key }) => key !== generation))
      throw refused(`a claim of a generation beside the staging of ${generation}`);
    return [...wraps, ...unwrapped];
  }

  /** docs/spec/sync/keys.yaml, Staged */
  async file(fold: Audience, claims: readonly Claimed[]): Promise<void> {
    for (const claim of claims) {
      const held = await fold.file(this.ctx, claim);
      if (held !== null && !same(held, claim))
        throw refused(`a second wrap to ${claim.member} of ${this.#root}`);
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

function same(held: Claimed, claim: Claimed): boolean {
  return (
    held.kind === claim.kind &&
    (!("bytes" in held) ||
      !("bytes" in claim) ||
      (equal(held.bytes, claim.bytes) && equal(held.recipient, claim.recipient)))
  );
}

function equal(left: ArrayBuffer, right: ArrayBuffer): boolean {
  return Hex.encode(new Uint8Array(left)) === Hex.encode(new Uint8Array(right));
}

function ensureWrap(wrap: Wrap): Wrap {
  try {
    if (Suite.decode(new Uint8Array(wrap.bytes)) === undefined)
      throw unsuited("a wrap names a suite this version does not read.");
    const input = new Reader(new Uint8Array(wrap.bytes));
    readWrap(input);
    input.finish();
  } catch (error) {
    if (error instanceof EmbeddedError)
      throw refused(`a wrap the layout refuses: ${error.message}`);
    throw error;
  }
  if (wrap.recipient.byteLength !== 32) throw refused("a wrap's recipient is not 32 bytes");
  return wrap;
}

function refused(message: string) {
  return hostedError("EMBEDDED_INVALID_ARGUMENT", message);
}
