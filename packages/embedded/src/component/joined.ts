import { Hex } from "../lib/digest";
import { Partition } from "../lib/partition";
import type { Id, MutationCtx } from "./server";
import type { Admitted } from "../../../../docs/spec/sync/peers.yaml";
import type { Appended, Keyring } from "../../../../docs/spec/sync/keys.yaml";

/**
 * Which members an account's log holds joined: the seats table keeps one row for each member the
 * log names, `joined` while the deployment attributed its `Add`, so the members are one indexed
 * range, never a walk of the log ({@link Keyring}). The range is read once a call and kept as the
 * call moves it. A member leaving keeps its seat as `joined: false`, and its key's directory row
 * goes in the same transaction only under the principal whose account log ordered the leave, never
 * another's, so the relay drops it at that commit ({@link Appended}, {@link Admitted}).
 */
export class Joined {
  #rows: Map<string, Id<"seats">> | undefined;

  constructor(
    private readonly ctx: MutationCtx,
    /** The account log's user; none for a log no principal owns, which unlists nothing. */
    private readonly user: string | undefined,
  ) {}

  /** The members the keyring holds joined, one range. */
  async members(keyring: Id<"keyrings">): Promise<Set<string>> {
    return new Set((await this.#held(keyring)).keys());
  }

  /** An `Add` of `member` to an account's log: its seat, taken once, or taken again. */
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

  /** A `Remove` of `member` from an account's log: whether it was joined. */
  async leave(keyring: Id<"keyrings">, member: Uint8Array): Promise<boolean> {
    const rows = await this.#held(keyring);
    const named = Hex.encode(member);
    const row = rows.get(named);
    if (row === undefined) return false;
    rows.delete(named);
    await this.#unseat(named, row);
    return true;
  }

  /** A `Reset` signed by `signer`: every member but the signer leaves. */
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
