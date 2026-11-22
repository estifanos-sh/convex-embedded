import type { Keyring } from "../../../../docs/spec/sync/keys.yaml";
import type { Joined } from "./joined";
import type { Id, MutationCtx } from "./server";

type Seat = { row: Id<"seats"> | undefined; joined: boolean };

/**
 * Which members an audience's log names, joined or not: a seat is a member an `Add` or `Root` the
 * log has not removed put there, whoever signed it, so every `Add` counts toward {@link Keyring}
 * and a `Remove` takes back exactly what it counted. A seat is read once a call, then kept as
 * the call moves it.
 */
export class Named {
  readonly #seats = new Map<string, Seat>();

  constructor(
    private readonly ctx: MutationCtx,
    private readonly keyring: Id<"keyrings">,
    private readonly joined: Joined,
    private readonly fresh: boolean,
  ) {}

  /** An `Add` or `Root` of `member`: whether it names one more. */
  async add(member: string, attributed: boolean): Promise<boolean> {
    const seat = await this.#seat(member, false);
    if (seat.row === undefined) {
      const row = await this.ctx.db.insert("seats", {
        keyring: this.keyring,
        member,
        joined: attributed,
      });
      this.#seats.set(member, { row, joined: attributed });
      if (attributed) this.joined.enter(member, row);
      return true;
    }
    if (attributed && !seat.joined) {
      await this.ctx.db.patch("seats", seat.row, { joined: true });
      seat.joined = true;
      this.joined.enter(member, seat.row);
    }
    return false;
  }

  /** Whether the log names `member`. */
  async holds(member: string): Promise<boolean> {
    return (await this.#seat(member, true)).row !== undefined;
  }

  /** A `Remove` of `member` signed by an attributed device: whether the log named it. */
  async remove(member: string): Promise<boolean> {
    const seat = await this.#seat(member, true);
    if (seat.row === undefined) return false;
    await this.ctx.db.delete("seats", seat.row);
    if (seat.joined) this.joined.forget(member);
    this.#seats.set(member, { row: undefined, joined: false });
    return true;
  }

  async #seat(member: string, joinedFirst: boolean): Promise<Seat> {
    const held = this.#seats.get(member);
    if (held !== undefined) return held;
    let seat: Seat = { row: undefined, joined: false };
    const row = joinedFirst ? await this.joined.rowOf(this.keyring, member) : undefined;
    if (row !== undefined) seat = { row, joined: true };
    else if (!this.fresh) {
      const found = await this.ctx.db
        .query("seats")
        .withIndex("by_keyring_and_member", (q) =>
          q.eq("keyring", this.keyring).eq("member", member),
        )
        .first();
      if (found !== null) seat = { row: found._id, joined: found.joined };
    }
    this.#seats.set(member, seat);
    return seat;
  }
}
