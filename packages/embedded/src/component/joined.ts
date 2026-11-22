import { Hex } from "../lib/digest";
import type { Id, MutationCtx } from "./server";
import type { Keyring } from "../../../../docs/spec/sync/keys.yaml";

/**
 * Which members a keyring's log holds joined: the seats table keeps one row for each member the
 * log names, `joined` while the deployment attributed its `Add`, so the members are one indexed
 * range, never a walk of the log ({@link Keyring}). The range is read once a call and kept as the
 * call moves it, and a member leaving is one delete.
 */
export class Joined {
  #rows: Map<string, Id<"seats">> | undefined;

  constructor(private readonly ctx: MutationCtx) {}

  /** The members the keyring holds joined, one range. */
  async members(keyring: Id<"keyrings">): Promise<Set<string>> {
    return new Set((await this.#held(keyring)).keys());
  }

  /** The seat of `member` while it is joined. */
  async rowOf(keyring: Id<"keyrings">, member: string): Promise<Id<"seats"> | undefined> {
    return (await this.#held(keyring)).get(member);
  }

  /** `member` took the seat `row` joined, once the range is read. */
  enter(member: string, row: Id<"seats">): void {
    this.#rows?.set(member, row);
  }

  /** `member` left. */
  forget(member: string): void {
    this.#rows?.delete(member);
  }

  /** An `Add` of `member` to an account's log: its seat, taken once. */
  async join(keyring: Id<"keyrings">, member: string): Promise<void> {
    const rows = await this.#held(keyring);
    if (rows.has(member)) return;
    rows.set(member, await this.ctx.db.insert("seats", { keyring, member, joined: true }));
  }

  /** A `Remove` of `member` from an account's log: whether it was joined. */
  async leave(keyring: Id<"keyrings">, member: Uint8Array): Promise<boolean> {
    const rows = await this.#held(keyring);
    const named = Hex.encode(member);
    const row = rows.get(named);
    if (row === undefined) return false;
    rows.delete(named);
    await this.ctx.db.delete("seats", row);
    return true;
  }

  /** A `Reset` signed by `signer`: every member but the signer leaves, one delete each. */
  async dismiss(keyring: Id<"keyrings">, signer: Uint8Array): Promise<void> {
    const rows = await this.#held(keyring);
    const kept = Hex.encode(signer);
    for (const [member, row] of rows) {
      if (member === kept) continue;
      rows.delete(member);
      await this.ctx.db.delete("seats", row);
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
