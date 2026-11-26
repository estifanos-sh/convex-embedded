import type { Keyring, Paged } from "../../../../docs/spec/sync/keys.yaml";
import type { Id, MutationCtx } from "./server";

/**
 * Which members an audience's log names: a seat is a member an `Add` or `Root` the log has not
 * removed put there, so every `Add` counts toward {@link Keyring} and a `Remove` takes back
 * exactly what it counted. Each member's seat is one point read, once a call, then kept as the
 * call moves it, so a call costs one range for each member it touches, whatever the audience's
 * size ({@link Paged}).
 */
export class Named {
  readonly #seats = new Map<string, Id<"seats"> | undefined>();

  constructor(
    private readonly ctx: MutationCtx,
    private readonly keyring: Id<"keyrings">,
    private readonly fresh: boolean,
  ) {}

  /** An `Add` or `Root` of `member`: whether it names one more. */
  async add(member: string): Promise<boolean> {
    if ((await this.#seat(member)) !== undefined) return false;
    const row = await this.ctx.db.insert("seats", {
      keyring: this.keyring,
      member,
      joined: true,
    });
    this.#seats.set(member, row);
    return true;
  }

  /** Whether the log names `member`. */
  async holds(member: string): Promise<boolean> {
    return (await this.#seat(member)) !== undefined;
  }

  /** A `Remove` of `member`: whether the log named it. */
  async remove(member: string): Promise<boolean> {
    const row = await this.#seat(member);
    if (row === undefined) return false;
    await this.ctx.db.delete("seats", row);
    this.#seats.set(member, undefined);
    return true;
  }

  async #seat(member: string): Promise<Id<"seats"> | undefined> {
    if (this.#seats.has(member)) return this.#seats.get(member);
    const found = this.fresh
      ? null
      : await this.ctx.db
          .query("seats")
          .withIndex("by_keyring_and_member", (q) =>
            q.eq("keyring", this.keyring).eq("member", member),
          )
          .unique();
    const row = found?._id;
    this.#seats.set(member, row);
    return row;
  }
}
