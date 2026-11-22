import { Hex } from "../lib/digest";
import type { Id, MutationCtx } from "./server";
import type { Keyring } from "../../../../docs/spec/sync/keys.yaml";

/**
 * Which members a keyring's log holds joined: the entries table keeps `joined` on the one row of
 * each member currently in it, so the members are one indexed range, never a walk of the log
 * ({@link Keyring}).
 */
export class Joined {
  constructor(private readonly ctx: MutationCtx) {}

  /** The members the keyring holds joined, one range. */
  async members(keyring: Id<"keyrings">): Promise<Set<string>> {
    const held = new Set<string>();
    for await (const row of this.ctx.db
      .query("entries")
      .withIndex("by_keyring_and_joined", (q) => q.eq("keyring", keyring).eq("joined", true)))
      if (row.member !== undefined) held.add(row.member);
    return held;
  }

  /** A `Remove` of `member`: the row that joined it no longer does; whether one did. */
  async leave(keyring: Id<"keyrings">, member: Uint8Array): Promise<boolean> {
    const last = await this.ctx.db
      .query("entries")
      .withIndex("by_keyring_and_member_and_at", (q) =>
        q.eq("keyring", keyring).eq("member", Hex.encode(member)),
      )
      .order("desc")
      .first();
    if (last?.joined !== true) return false;
    await this.ctx.db.patch("entries", last._id, { joined: false });
    return true;
  }

  /** A `Reset` signed by `signer`: every member but the signer leaves, one read each. */
  async dismiss(keyring: Id<"keyrings">, signer: Uint8Array): Promise<void> {
    const kept = Hex.encode(signer);
    const gone: Id<"entries">[] = [];
    for await (const row of this.ctx.db
      .query("entries")
      .withIndex("by_keyring_and_joined", (q) => q.eq("keyring", keyring).eq("joined", true)))
      if (row.member !== kept) gone.push(row._id);
    for (const id of gone) await this.ctx.db.patch("entries", id, { joined: false });
  }
}
