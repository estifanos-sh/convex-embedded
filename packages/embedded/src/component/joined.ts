import { Hex } from "../lib/digest";
import { Partition } from "../lib/partition";
import type { Id, MutationCtx } from "./server";
import type { Admitted } from "../../../../docs/spec/sync/peers.yaml";
import type { Appended, Keyring } from "../../../../docs/spec/sync/keys.yaml";

/** {@link Keyring}, {@link Appended}, {@link Admitted} */
export class Joined {
  #rows: Map<string, Id<"seats">> | undefined;

  constructor(
    private readonly ctx: MutationCtx,
    private readonly user: string | undefined,
  ) {}

  async members(keyring: Id<"keyrings">): Promise<Set<string>> {
    return new Set((await this.#held(keyring)).keys());
  }

  async join(keyring: Id<"keyrings">, member: string): Promise<void> {
    const rows = await this.#held(keyring);
    if (rows.has(member)) return;
    const left = await this.ctx.db
      .query("seats")
      .withIndex("by_keyring_and_member", (q) => q.eq("keyring", keyring).eq("member", member))
      .first();
    if (left === null)
      rows.set(member, await this.ctx.db.insert("seats", { keyring, member, joined: true }));
    else {
      await this.ctx.db.patch("seats", left._id, { joined: true });
      rows.set(member, left._id);
    }
  }

  async leave(keyring: Id<"keyrings">, member: Uint8Array): Promise<boolean> {
    const rows = await this.#held(keyring);
    const named = Hex.encode(member);
    const row = rows.get(named);
    if (row === undefined) return false;
    rows.delete(named);
    await this.#unseat(named, row);
    return true;
  }

  async dismiss(keyring: Id<"keyrings">, signer: Uint8Array): Promise<void> {
    const rows = await this.#held(keyring);
    const kept = Hex.encode(signer);
    for (const [member, row] of rows) {
      if (member === kept) continue;
      rows.delete(member);
      await this.#unseat(member, row);
    }
  }

  async #unseat(member: string, row: Id<"seats">): Promise<void> {
    await this.ctx.db.patch("seats", row, { joined: false });
    const listed = await this.ctx.db
      .query("directory")
      .withIndex("by_key", (q) => q.eq("key", member))
      .unique();
    if (
      listed !== null &&
      this.user !== undefined &&
      listed.principal === Partition.encode(this.user)
    ) {
      await this.ctx.db.delete("directory", listed._id);
      for (const published of await this.ctx.db
        .query("published")
        .withIndex("by_key", (q) => q.eq("key", member))
        .collect())
        await this.ctx.db.delete("published", published._id);
    }
  }

  async #held(keyring: Id<"keyrings">): Promise<Map<string, Id<"seats">>> {
    if (this.#rows !== undefined) return this.#rows;
    const rows = new Map<string, Id<"seats">>();
    for await (const seat of this.ctx.db
      .query("seats")
      .withIndex("by_keyring_and_joined", (q) => q.eq("keyring", keyring).eq("joined", true)))
      rows.set(seat.member, seat._id);
    this.#rows = rows;
    return rows;
  }
}
