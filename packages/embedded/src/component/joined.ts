import { Hex } from "../lib/digest";
import { Changer } from "./changer";
import { Partition } from "../lib/partition";
import type { Doc, Id, MutationCtx } from "./server";
import type { Admitted } from "../../../../docs/spec/sync/peers.yaml";
import type { Appended, Attributed, Keyring } from "../../../../docs/spec/sync/keys.yaml";

/** {@link Attributed} */
export type Role = Doc<"seats">["role"];

/** {@link Keyring}, {@link Appended}, {@link Admitted} */
export class Joined {
  constructor(
    private readonly ctx: MutationCtx,
    private readonly user: string | undefined,
  ) {}

  async holds(keyring: Id<"keyrings">, member: string): Promise<boolean> {
    return (await this.#seat(keyring, member))?.joined === true;
  }

  async role(keyring: Id<"keyrings">, member: string): Promise<Role | undefined> {
    const seat = await this.#seat(keyring, member);
    return seat?.joined === true ? seat.role : undefined;
  }

  async join(keyring: Id<"keyrings">, member: string, role: Role): Promise<Role> {
    const seat = await this.#seat(keyring, member);
    if (seat === null) await this.ctx.db.insert("seats", { keyring, member, joined: true, role });
    else if (seat.joined) return seat.role;
    else await this.ctx.db.patch("seats", seat._id, { joined: true, role });
    return role;
  }

  async spend(keyring: Id<"keyrings">, member: string): Promise<void> {
    const seat = await this.#seat(keyring, member);
    if (seat !== null) await this.ctx.db.patch("seats", seat._id, { role: "spent" });
  }

  async leave(keyring: Id<"keyrings">, member: Uint8Array): Promise<boolean> {
    const named = Hex.encode(member);
    const seat = await this.#seat(keyring, named);
    if (seat === null || !seat.joined) return false;
    await this.#unseat(named, seat._id);
    return true;
  }

  async dismiss(keyring: Id<"keyrings">, signer: Uint8Array): Promise<void> {
    const kept = Hex.encode(signer);
    for (const seat of await this.ctx.db
      .query("seats")
      .withIndex("by_keyring_and_joined", (q) => q.eq("keyring", keyring).eq("joined", true))
      .collect())
      if (seat.member !== kept) await this.#unseat(seat.member, seat._id);
  }

  #seat(keyring: Id<"keyrings">, member: string): Promise<Doc<"seats"> | null> {
    return this.ctx.db
      .query("seats")
      .withIndex("by_keyring_and_member", (q) => q.eq("keyring", keyring).eq("member", member))
      .first();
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
    )
      await new Changer(this.ctx).drop(listed);
  }
}
